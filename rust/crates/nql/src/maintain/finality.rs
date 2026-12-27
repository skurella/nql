//! When a row of a view's result is final: nothing that can still come would
//! change it. Read off the plan the view runs, before anything runs.
//!
//! A watermark says that no row of an event time before it comes any more. The
//! rows of the result are those of one source, the anchor, or groups of them
//! by a window of its event time. Rows of another source that changes are read
//! through a match whose event times are bounded against the anchor's.
//!
//! A wrong final row is the worst the engine can do and a refusal costs
//! little: what is accepted is listed, node by node, and anything else is
//! refused.

use std::collections::{BTreeMap, BTreeSet};

use super::motion::Motion;
use super::sources::SourceId;
use super::view::View;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::slots::slots;
use crate::stdlib::time_functions::{duration_of, window_of};
use crate::types::element::Kind;
use crate::types::time::Length;
use crate::types::ty::list_depth;
use crate::types::value::Value;

const SECOND: i128 = 1_000_000_000;

/// The levels at which each node's value holds the rows of one list.
type Held = BTreeMap<NodeId, BTreeSet<usize>>;

/// How long a window of `length` is, in seconds, to compare windows by.
fn nominal(length: Length) -> i128 {
    match length {
        Length::Seconds(seconds) => i128::from(seconds),
        Length::Months(months) => i128::from(months) * 30 * 86_400,
    }
}

/// The window of event time that a group's key names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// The time itself.
    Instant,
    /// The window of this length, or unit, that the time falls in.
    Truncated(Length),
    /// Windows of `size`, one starting every `every`.
    Sliding { size: Length, every: Length },
}

/// Another source's rows that rows of the anchor look at.
#[derive(Clone, Debug)]
pub struct Matched {
    pub source: SourceId,
    pub field: String,
    /// A row at `t` looks at rows from `t - behind`, in nanoseconds; None:
    /// from any time before, so they are kept for ever.
    pub behind: Option<i128>,
    /// And at rows before `t + ahead`.
    pub ahead: i128,
}

/// What makes rows final.
#[derive(Clone, Debug)]
pub struct Until {
    pub anchor: SourceId,
    /// The anchor's event time.
    pub field: String,
    /// Where the result's rows are groups: the group's node, which field of its
    /// key is the window, and how far that is from the event time.
    pub groups: Option<(NodeId, usize, Span, i128)>,
    pub matched: Vec<Matched>,
    /// Where the result's rows are sessions.
    pub sessions: Option<Sessions>,
}

/// The sessions of each group's rows, whose groups stay open.
#[derive(Clone, Copy, Debug)]
pub struct Sessions {
    /// The node of the sessions of each group.
    pub node: NodeId,
    /// The times of each group's rows, which the sessions are of.
    pub times: NodeId,
    /// The pause, in nanoseconds, that ends one.
    pub gap: i128,
}

impl Until {
    /// Whether closing can forget groups: every row is in a group of one
    /// source's rows, and no other source's rows are looked at.
    pub(super) fn forgets(&self) -> bool {
        self.groups.is_some() && self.matched.is_empty()
    }
}

/// Why no row would ever be final, and the node to blame.
#[derive(Clone, Debug)]
pub struct Never {
    pub why: String,
    pub node: NodeId,
}

/// When the rows of a view's result are final.
#[derive(Clone, Debug)]
pub enum Finality {
    /// As they come: they only come, each after those there are.
    Arrival,
    /// As watermarks pass.
    Watermark(Until),
    Never(Never),
}

/// Whether an operation acts on each element by itself, though it is given
/// lists.
fn pointwise(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Direct { .. } | Operation::Windows | Operation::Split
    )
}

/// Which rows the first axis of a node's value has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Rows(SourceId),
    Groups(SourceId, NodeId),
}

/// An event time, or what is made of one: a value from `low` to `high`
/// after the time, in nanoseconds.
#[derive(Clone, Debug)]
struct Time {
    source: SourceId,
    span: Span,
    low: i128,
    high: i128,
    /// The match whose found rows it is read of; None: of the row itself.
    via: Option<NodeId>,
}

enum Read {
    Time(Time),
    /// A part of a time that comes again, and the function that takes it.
    Again(String),
}

struct Analysis<'v> {
    view: &'v View,
    plan: &'v Plan,
}

impl Analysis<'_> {
    fn name(&self, source: SourceId) -> &str {
        &self.view.sources[source.0].name
    }

    fn event_time(&self, source: SourceId) -> Option<(&str, bool)> {
        self.view.sources[source.0].reader().event_time()
    }

    fn changes(&self, node: NodeId) -> bool {
        self.view.motions[node.index()].changes()
    }

    /// The value written in the query that `node` repeats.
    fn constant(&self, node: NodeId) -> Option<Value> {
        match self.plan.kind(node) {
            NodeKind::Literal { value } => Some(value.clone()),
            NodeKind::Lift { producer, .. } => self.constant(*producer),
            NodeKind::Function {
                signature,
                arguments,
            } if signature.function.name == "-" => match arguments.as_slice() {
                &[negated] => match self.constant(negated)? {
                    Value::Int(n) => n.checked_neg().map(Value::Int),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        }
    }

    /// The node whose value the field `name` of `node`'s structs is.
    fn field_node(&self, node: NodeId, name: &str) -> Option<NodeId> {
        match self.plan.kind(node) {
            NodeKind::Struct { fields } => fields
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, node)| *node),
            NodeKind::Projection { value, .. } => self.field_node(*value, name),
            NodeKind::GroupBy { input, .. } if name == "value" => Some(*input),
            NodeKind::GroupBy { key, .. } if name == "key" => Some(*key),
            _ => None,
        }
    }

    /// What the field `name` of `node`'s structs says about an event time.
    fn field(&self, node: NodeId, name: &str) -> Option<Read> {
        if let Some(&source) = self.view.reads.sources.get(&node) {
            let (field, _) = self.event_time(source)?;
            let time = Time {
                source,
                span: Span::Instant,
                low: 0,
                high: 0,
                via: None,
            };
            return (field == name).then_some(Read::Time(time));
        }
        match self.plan.kind(node) {
            NodeKind::Struct { .. } => self.read(self.field_node(node, name)?),
            NodeKind::Projection { value: inner, .. }
            | NodeKind::Filter { input: inner, .. }
            | NodeKind::Flatten { input: inner }
            | NodeKind::Lift {
                producer: inner, ..
            } => self.field(*inner, name),
            NodeKind::Match { target, .. } => match self.field(*target, name)? {
                Read::Time(time) => Some(Read::Time(Time {
                    via: Some(node),
                    ..time
                })),
                again => Some(again),
            },
            NodeKind::Apply {
                operation: Operation::Sort { .. } | Operation::Slice { .. },
                arguments,
                ..
            } => self.field(arguments[0], name),
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => self.field(self.field_node(*producer, field_name)?, name),
            _ => None,
        }
    }

    /// What `node`'s values say about an event time.
    fn read(&self, node: NodeId) -> Option<Read> {
        match self.plan.kind(node) {
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => self.field(*producer, field_name),
            NodeKind::Lift { producer, .. } => self.read(*producer),
            NodeKind::Function {
                signature,
                arguments,
            } => self.call(&signature.function.name, arguments),
            NodeKind::Apply {
                operation: Operation::Windows,
                arguments,
                ..
            } => {
                let time = self.exact(arguments[0])?;
                let length = |node| window_of(&self.constant(node)?).ok();
                let span = Span::Sliding {
                    size: length(arguments[1])?,
                    every: length(arguments[2])?,
                };
                Some(Read::Time(Time { span, ..time }))
            }
            _ => None,
        }
    }

    /// The event time that `node` reads, or bounds: a time moved, or cut to
    /// the start of its window.
    fn bounded(&self, node: NodeId) -> Option<Time> {
        match self.read(node)? {
            Read::Time(time) if !matches!(time.span, Span::Sliding { .. }) => Some(time),
            _ => None,
        }
    }

    /// The event time that `node` reads, moved by a length known exactly.
    fn exact(&self, node: NodeId) -> Option<Time> {
        self.bounded(node)
            .filter(|time| time.span == Span::Instant && time.low == time.high)
    }

    fn call(&self, name: &str, arguments: &[NodeId]) -> Option<Read> {
        let time = self.bounded(*arguments.first()?)?;
        let constant = |at: usize| self.constant(*arguments.get(at)?);
        let truncated = |length| {
            // The start of the window is at most a length before the time.
            let longest = match length {
                Length::Seconds(seconds) => i128::from(seconds),
                Length::Months(months) => i128::from(months) * 31 * 86_400,
            };
            let span = match (time.span, time.low, time.high) {
                (Span::Instant, 0, 0) => Span::Truncated(length),
                _ => Span::Instant,
            };
            Read::Time(Time {
                span,
                low: time.low - longest * SECOND,
                ..time.clone()
            })
        };
        // A time moved is no longer the start of a window.
        let moved = |by: i128| {
            Some(Read::Time(Time {
                span: Span::Instant,
                low: time.low.checked_add(by)?,
                high: time.high.checked_add(by)?,
                ..time.clone()
            }))
        };
        match name {
            "truncate" => Some(truncated(window_of(&constant(1)?).ok()?)),
            "date" => Some(truncated(Length::Seconds(86_400))),
            "add_seconds" | "add_days" => {
                let Value::Int(n) = constant(1)? else {
                    return None;
                };
                let unit = if name == "add_days" { 86_400 } else { 1 };
                moved(i128::from(n) * unit * SECOND)
            }
            "add" => moved(i128::from(duration_of(&constant(1)?).ok()?) * SECOND),
            "year" | "quarter" | "month" | "day" | "weekday" | "hour" | "minute" | "second" => {
                Some(Read::Again(name.to_string()))
            }
            _ => None,
        }
    }

    /// The axis that the nodes of `inputs` share; an error where they differ.
    fn shared(&self, axes: &[Option<Axis>], inputs: &[NodeId]) -> Result<Option<Axis>, Never> {
        let mut shared = None;
        for &input in inputs {
            let Some(axis) = axes[input.index()] else {
                continue;
            };
            if shared.is_some_and(|other| other != axis) {
                let (Axis::Rows(source) | Axis::Groups(source, _)) = axis;
                let why = format!(
                    "this reads '{}' apart from the rows of the result, so that what comes \
                     later changes rows already given",
                    self.name(source)
                );
                return Err(Never { why, node: input });
            }
            shared = Some(axis);
        }
        Ok(shared)
    }

    /// The axis of a source that changes, read at `node`.
    fn scanned(&self, node: NodeId, source: SourceId) -> Result<Option<Axis>, Never> {
        let name = self.name(source);
        let why = if !matches!(self.plan.ty(node).kind, Kind::List(_)) {
            format!("'{name}' is a value that changes, and with it rows already given")
        } else {
            match self.event_time(source) {
                Some((_, true)) => return Ok(Some(Axis::Rows(source))),
                Some((field, false)) => format!(
                    "'{name}' has no watermark: give it a lateness beside event_time: {field}, \
                     0s where its rows come in order"
                ),
                None if self.view.sources[source.0].reader().arrives() => format!(
                    "'{name}' has no event time, so that nothing says when no more of its rows \
                     come: give it event_time and lateness"
                ),
                None => format!(
                    "'{name}' can change at any time, so no row that reads it is ever final: \
                     with changes: false in its options it is read once"
                ),
            }
        };
        Err(Never { why, node })
    }

    /// Whether a key of this time says which window of `source`'s rows a
    /// group is: the row's own, and a window's start or the time moved.
    fn names_window(&self, time: &Time, source: SourceId) -> bool {
        let own = time.source == source && time.via.is_none();
        let window = match time.span {
            Span::Instant => time.low == time.high,
            Span::Truncated(_) => time.low <= 0 && time.high == 0,
            Span::Sliding { .. } => true,
        };
        own && window
    }

    /// The field of the key that says which window a group is in: of several,
    /// the shortest, which ends first, however they are written.
    fn window_field(&self, key: NodeId, source: SourceId) -> Option<(usize, Span, i128)> {
        let NodeKind::Struct { fields } = self.plan.kind(key) else {
            return None;
        };
        let found =
            fields
                .iter()
                .enumerate()
                .filter_map(|(at, (_, field))| match self.read(*field)? {
                    Read::Time(time) if self.names_window(&time, source) => {
                        Some((at, time.span, time.low))
                    }
                    _ => None,
                });
        found.min_by_key(|&(_, span, _)| match span {
            Span::Instant => 0,
            Span::Truncated(length) => nominal(length),
            Span::Sliding { size, .. } => nominal(size),
        })
    }

    /// The window a group by `key` is closed by, over rows of `source`.
    fn window(&self, node: NodeId, key: NodeId, source: SourceId) -> Result<Axis, Never> {
        let NodeKind::Struct { fields } = self.plan.kind(key) else {
            let why = "this is one value over all rows, which is final when they have all come"
                .to_string();
            return Err(Never { why, node });
        };
        if self.window_field(key, source).is_some() {
            return Ok(Axis::Groups(source, node));
        }
        for (_, field) in fields {
            if let Some(Read::Again(function)) = self.read(*field) {
                let time = self.event_time(source).map_or("ts", |(field, _)| field);
                let unit = match function.as_str() {
                    "weekday" => "day",
                    other => other,
                };
                let why = format!(
                    "{function}({time}) comes again, so that a group by it never closes; \
                         truncate({time}, \"{unit}\") does not"
                );
                return Err(Never { why, node: *field });
            }
        }
        let time = self.event_time(source).map_or("ts", |(field, _)| field);
        let why = format!(
            "a group by this never closes, as a row of it can always come: group by a window \
             of {time} too, as truncate({time}, \"hour\")"
        );
        Err(Never { why, node: key })
    }

    /// The axis of each node whose value changes. With `sessions`, groups
    /// need no window: their sessions close them.
    fn axes(&self, sessions: bool) -> Result<Vec<Option<Axis>>, Never> {
        let mut axes: Vec<Option<Axis>> = vec![None; self.plan.len()];
        for &node in &self.view.order {
            if !self.changes(node) {
                continue;
            }
            let rule = self.view.rules.get(node);
            let outer = rule.outer().map_or(&[][..], |(_, outer)| outer);
            let inputs: Vec<NodeId> = rule.inputs().iter().chain(outer).copied().collect();
            let depth = list_depth(self.plan.ty(node));
            let over_all = |what: &str| {
                let why = format!("{what}, which changes for as long as rows come");
                Err(Never { why, node })
            };
            let whole = "this takes the rows as a whole (their order, or which)";
            axes[node.index()] = match self.plan.kind(node) {
                _ if self.view.reads.sources.contains_key(&node) => {
                    self.scanned(node, self.view.reads.sources[&node])?
                }
                NodeKind::GroupBy { input, key } if depth == 1 => match axes[input.index()] {
                    Some(Axis::Rows(source)) if sessions => Some(Axis::Groups(source, node)),
                    Some(Axis::Rows(source)) => Some(self.window(node, *key, source)?),
                    _ => return over_all("these are groups of groups"),
                },
                NodeKind::Aggregate { .. } if self.plan.context_depth(node) == 0 => {
                    return over_all("this is one value over all rows");
                }
                NodeKind::Cast { depth: 0, .. } | NodeKind::ListLiteral { depth: 0, .. } => {
                    return over_all(whole);
                }
                NodeKind::Apply {
                    operation, depth, ..
                } if *depth == 0 && !pointwise(operation) => return over_all(whole),
                // A list repeated for each row is read apart from it.
                NodeKind::Lift {
                    producer,
                    zip_depth: 0,
                    ..
                } if axes[producer.index()].is_some() => {
                    let Some(Axis::Rows(source) | Axis::Groups(source, _)) = axes[producer.index()]
                    else {
                        unreachable!("an axis");
                    };
                    let why = format!(
                        "this reads '{}' apart from the rows of the result, so that what comes \
                         later changes rows already given",
                        self.name(source)
                    );
                    return Err(Never {
                        why,
                        node: *producer,
                    });
                }
                NodeKind::Match { target, donor, .. } => {
                    // The target's rows are bounded by what filters them.
                    let found = axes[donor.index()];
                    if axes[target.index()].is_some() && !matches!(found, Some(Axis::Rows(_))) {
                        return over_all("this matches rows against what is not a source's rows");
                    }
                    found
                }
                // What gives for each row from that row.
                NodeKind::FieldAccess { .. }
                | NodeKind::Struct { .. }
                | NodeKind::ListLiteral { .. }
                | NodeKind::Projection { .. }
                | NodeKind::Lift { .. }
                | NodeKind::Filter { .. }
                | NodeKind::Function { .. }
                | NodeKind::Aggregate { .. }
                | NodeKind::Apply { .. }
                | NodeKind::Cast { .. }
                | NodeKind::Coalesce { .. }
                | NodeKind::HasValue { .. }
                | NodeKind::Flatten { .. }
                | NodeKind::GroupBy { .. } => self.shared(&axes, &inputs)?,
                NodeKind::Link { link, .. } if link.to.is_empty() => self.shared(&axes, &inputs)?,
                NodeKind::Dynamic(_) if depth > 0 => self.shared(&axes, &inputs)?,
                _ => return over_all("final rows are not known for what this does"),
            };
        }
        Ok(axes)
    }

    /// The bounds that `filter`, over a match, sets the found rows' times to.
    fn bounds(
        &self,
        predicate: NodeId,
        anchor: SourceId,
        found_by: NodeId,
        matched: &mut Matched,
    ) -> Option<i128> {
        let NodeKind::Function {
            signature,
            arguments,
        } = self.plan.kind(predicate)
        else {
            return None;
        };
        let name = signature.function.name.as_str();
        let &[left, right] = arguments.as_slice() else {
            return None;
        };
        let mut ahead = None;
        if name == "and" {
            for side in [left, right] {
                let found = self.bounds(side, anchor, found_by, matched);
                ahead = [ahead, found].into_iter().flatten().min();
            }
            return ahead;
        }
        let (left, right) = (self.bounded(left)?, self.bounded(right)?);
        // As `found OP own`.
        let of_match = |time: &Time| time.via == Some(found_by);
        let (found, own, name) = if of_match(&left) && right.via.is_none() {
            (left, right, name)
        } else if of_match(&right) && left.via.is_none() {
            let flipped = match name {
                "<" => ">",
                "<=" => ">=",
                ">" => "<",
                ">=" => "<=",
                other => other,
            };
            (right, left, flipped)
        } else {
            return None;
        };
        if found.source != matched.source || own.source != anchor {
            return None;
        }
        // The found row's time is before `own - found.low`, and after
        // `own - found.high`.
        if matches!(name, ">" | ">=" | "=") {
            let behind = found.high.checked_sub(own.low)?;
            let behind = matched.behind.map_or(behind, |other| other.min(behind));
            matched.behind = Some(behind);
        }
        let ahead = own.high.checked_sub(found.low)?;
        match name {
            "<" => Some(ahead),
            "<=" | "=" => ahead.checked_add(1),
            _ => None,
        }
    }

    /// Whether `node` takes all of a list at level `axis` of what it reads,
    /// rather than each of its rows by itself. What is not known to do the
    /// latter is taken to do the former.
    fn takes_whole(&self, node: NodeId, axis: usize, held: &Held) -> bool {
        // Whether the node is run once for each row of the list.
        let per_row = |depth: usize| depth > axis;
        let outer = || list_depth(self.plan.ty(node)).saturating_sub(1);
        match self.plan.kind(node) {
            NodeKind::FieldAccess { .. }
            | NodeKind::Struct { .. }
            | NodeKind::Projection { .. }
            | NodeKind::Function { .. }
            | NodeKind::Coalesce { .. }
            | NodeKind::HasValue { .. }
            | NodeKind::Lift { .. }
            | NodeKind::Filter { .. } => false,
            NodeKind::Aggregate { .. } => !per_row(self.plan.context_depth(node)),
            NodeKind::Cast { depth, .. } | NodeKind::ListLiteral { depth, .. } => !per_row(*depth),
            NodeKind::Apply {
                operation, depth, ..
            } => !pointwise(operation) && !per_row(*depth),
            NodeKind::GroupBy { .. } | NodeKind::Flatten { .. } => !per_row(outer()),
            // Its donor gives its rows as far as `depth`, and no further.
            NodeKind::Match {
                target, zip_depth, ..
            } => held.contains_key(target) && !per_row(*zip_depth),
            _ => true,
        }
    }

    /// At which levels the values of the nodes that read `from`, itself among
    /// them, hold its rows, `from` holding them at level `axis`; but for the
    /// nodes `sealed` and what reads only through them.
    fn held(&self, from: NodeId, axis: usize, sealed: &[NodeId]) -> Held {
        let mut held = Held::from([(from, BTreeSet::from([axis]))]);
        for &node in &self.view.order {
            if node == from || sealed.contains(&node) {
                continue;
            }
            let of = |node: &NodeId| held.get(node).into_iter().flatten().copied();
            let levels: BTreeSet<usize> = match self.plan.kind(node) {
                // The donor's levels, then the producer's past those paired.
                NodeKind::Lift {
                    producer,
                    donor,
                    zip_depth,
                    depth,
                } => {
                    let paired = of(producer).filter(|level| level < zip_depth);
                    let past = of(producer).filter(|level| level >= zip_depth);
                    let past = past.map(|level| level - zip_depth + depth);
                    let donor = of(donor).filter(|level| level < depth);
                    donor.chain(paired).chain(past).collect()
                }
                NodeKind::Match {
                    target,
                    donor,
                    zip_depth,
                    depth,
                    ..
                } => {
                    let paired = of(target).filter(|level| level < zip_depth);
                    let donor = of(donor).filter(|level| level < depth);
                    donor.chain(paired).collect()
                }
                kind => slots(kind)
                    .iter()
                    .flat_map(|slot| of(&slot.child))
                    .collect(),
            };
            let reads = slots(self.plan.kind(node));
            if reads.iter().any(|slot| held.contains_key(&slot.child)) {
                held.insert(node, levels);
            }
        }
        held
    }

    /// Whether `node` takes all of some list of the rows that are `held`.
    fn gathers(&self, node: NodeId, held: &Held) -> bool {
        let reads = slots(self.plan.kind(node));
        let levels = reads.iter().filter_map(|slot| held.get(&slot.child));
        let mut levels = levels.flatten();
        levels.any(|&axis| self.takes_whole(node, axis, held))
    }

    /// The node whose rows `node` repeats, or is.
    fn repeated(&self, node: NodeId) -> NodeId {
        match self.plan.kind(node) {
            NodeKind::Lift { producer, .. } => self.repeated(*producer),
            _ => node,
        }
    }

    /// Whether `predicate` reads the rows that `found` gives only each by
    /// itself, but for those a filter in `bounded` has bounded.
    fn row_by_row(&self, predicate: NodeId, found: NodeId, bounded: &[NodeId]) -> bool {
        let NodeKind::Match { depth, .. } = self.plan.kind(found) else {
            return false;
        };
        let held = self.held(found, *depth, bounded);
        let mut seen = BTreeSet::new();
        let mut open = vec![predicate];
        while let Some(node) = open.pop() {
            if node == found || !held.contains_key(&node) || !seen.insert(node) {
                continue;
            }
            if self.gathers(node, &held) {
                return false;
            }
            open.extend(slots(self.plan.kind(node)).iter().map(|slot| slot.child));
        }
        true
    }

    /// Whether the root reads `node` other than through `but`.
    fn reached(&self, node: NodeId, but: &[NodeId]) -> bool {
        let mut seen: BTreeSet<NodeId> = but.iter().copied().collect();
        let mut open = vec![self.view.root];
        while let Some(next) = open.pop() {
            if seen.insert(next) {
                open.extend(slots(self.plan.kind(next)).iter().map(|slot| slot.child));
            }
        }
        seen.contains(&node)
    }

    /// The other sources the anchor's rows look at, each bounded.
    fn matches(&self, anchor: SourceId) -> Result<Vec<Matched>, Never> {
        let mut found = Vec::new();
        for &node in &self.view.order {
            let NodeKind::Match { target, .. } = self.plan.kind(node) else {
                continue;
            };
            let Some(&source) = self.view.reads.sources.get(target) else {
                if self.changes(*target) {
                    let why = "this matches rows that are not a source's, which are not bounded \
                               here"
                        .to_string();
                    return Err(Never { why, node });
                }
                continue;
            };
            if !self.changes(*target) {
                continue;
            }
            let name = self.name(source);
            let Some((field, _)) = self.event_time(source) else {
                return Err(Never {
                    why: format!("'{name}' has no event time"),
                    node,
                });
            };
            // Every reader of the match but its filters and their predicates
            // sees all the rows of a key.
            let filters: Vec<(NodeId, NodeId)> = self
                .view
                .order
                .iter()
                .filter_map(|&filter| match self.plan.kind(filter) {
                    NodeKind::Filter { input, predicate } if self.repeated(*input) == node => {
                        Some((filter, *predicate))
                    }
                    _ => None,
                })
                .collect();
            // Each filter over the match bounds what is read through it; the
            // widest of them all holds. Only what is filtered may be read: a
            // way to the match past the filters sees every row of a key.
            let mut matched = Matched {
                source,
                field: field.to_string(),
                behind: Some(i128::MIN),
                ahead: i128::MIN,
            };
            let past: Vec<NodeId> = filters.iter().map(|(filter, _)| *filter).collect();
            let mut ahead = None;
            let row_by_row = filters
                .iter()
                .all(|&(_, predicate)| self.row_by_row(predicate, node, &past));
            if !filters.is_empty() && row_by_row && !self.reached(node, &past) {
                for &(_, predicate) in &filters {
                    let mut own = Matched {
                        behind: None,
                        ahead: 0,
                        ..matched.clone()
                    };
                    let Some(bound) = self.bounds(predicate, anchor, node, &mut own) else {
                        ahead = None;
                        break;
                    };
                    matched.behind = matched.behind.zip(own.behind).map(|(a, b)| a.max(b));
                    ahead = Some(ahead.map_or(bound, |other: i128| other.max(bound)));
                }
            }
            let Some(ahead) = ahead else {
                let time = self.event_time(anchor).map_or("ts", |(field, _)| field);
                let why = format!(
                    "the list of '{name}' rows never closes, as a later row can still match: \
                     bound it by the row's time, as {field} < add_seconds(t, 3600) where \
                     t: {time} is a field of the row"
                );
                return Err(Never { why, node });
            };
            matched.ahead = ahead;
            found.push(matched);
        }
        Ok(found)
    }

    /// Whether the rows are one per group, of which only the key and the first
    /// member are read, over rows that only come, each after those there are:
    /// a group's row is then as it stays when its first member comes.
    fn first_of_groups(&self) -> bool {
        let changing = self.view.sources.iter().filter(|s| s.motion.changes());
        let [source] = changing.collect::<Vec<_>>()[..] else {
            return false;
        };
        let rows = source.motion.rows();
        if rows.anywhere || rows.go || rows.moves || rows.element.changes() {
            return false;
        }
        let mut groups = false;
        // The members of a group, and structs that hold them.
        let mut members = BTreeSet::new();
        let mut holds = BTreeSet::new();
        for &node in &self.view.order {
            let kind = self.plan.kind(node);
            let children: Vec<NodeId> = slots(kind).iter().map(|slot| slot.child).collect();
            // Nothing else gives rows from more than the row they are of.
            let others = match kind {
                NodeKind::Match { target, .. } => self.changes(*target),
                NodeKind::Lift {
                    producer,
                    zip_depth: 0,
                    ..
                } => self.changes(*producer),
                NodeKind::Aggregate { .. } => self.plan.context_depth(node) == 0,
                NodeKind::Cast { depth: 0, .. } | NodeKind::ListLiteral { depth: 0, .. } => {
                    self.changes(node)
                }
                NodeKind::Apply {
                    operation, depth, ..
                } => *depth == 0 && !pointwise(operation) && self.changes(node),
                _ => false,
            };
            if others {
                return false;
            }
            match kind {
                NodeKind::GroupBy { input, key } => {
                    let held = |c: &NodeId| members.contains(c) || holds.contains(c);
                    if held(input) || held(key) {
                        return false;
                    }
                    groups = true;
                    holds.insert(node);
                }
                NodeKind::FieldAccess {
                    producer,
                    field_name,
                } => {
                    let field = self.field_node(*producer, field_name);
                    let value = field_name == "value" && holds.contains(producer);
                    let of_members = members.contains(producer);
                    if value || of_members || field.is_some_and(|f| members.contains(&f)) {
                        members.insert(node);
                    }
                }
                // The first member itself: not the first of a list each member
                // has, which every new member adds to.
                NodeKind::Apply {
                    operation: operation @ (Operation::Index | Operation::First),
                    arguments,
                    depth,
                } if members.contains(&arguments[0]) => {
                    let of_group = *depth == 1 && list_depth(self.plan.ty(arguments[0])) == 2;
                    let first = match operation {
                        Operation::Index => self.constant(arguments[1]) == Some(Value::Int(0)),
                        _ => true,
                    };
                    if !(of_group && first) {
                        return false;
                    }
                }
                NodeKind::Struct { .. } => {
                    let held = |c: &NodeId| members.contains(c) || holds.contains(c);
                    if children.iter().any(held) {
                        holds.insert(node);
                    }
                }
                // The donor gives only its rows, which are the groups'.
                NodeKind::Lift { producer, .. } => {
                    if members.contains(producer) || holds.contains(producer) {
                        return false;
                    }
                }
                NodeKind::Projection { value, .. } => {
                    if members.contains(value) || holds.contains(value) {
                        return false;
                    }
                }
                _ => {
                    let held = |c: &NodeId| members.contains(c) || holds.contains(c);
                    if children.iter().any(held) {
                        return false;
                    }
                }
            }
        }
        let root = self.view.root;
        groups && !members.contains(&root) && !holds.contains(&root)
    }

    /// The group whose members `node` is, if it is.
    fn group_of(&self, node: NodeId) -> Option<NodeId> {
        let NodeKind::FieldAccess {
            producer,
            field_name,
        } = self.plan.kind(node)
        else {
            return None;
        };
        match self.plan.kind(*producer) {
            NodeKind::GroupBy { .. } if field_name == "value" => Some(*producer),
            _ => self.group_of(self.field_node(*producer, field_name)?),
        }
    }

    /// When a result of the sessions of groups is final; None for a result
    /// without sessions.
    fn sessions(&self) -> Option<Result<Finality, Never>> {
        let order = &self.view.order;
        let (node, gap, members, times) = order.iter().find_map(|&node| {
            let NodeKind::Apply {
                operation: Operation::Sessions { gap },
                arguments,
                ..
            } = self.plan.kind(node)
            else {
                return None;
            };
            let found = (node, *gap, arguments[0], arguments[1]);
            self.changes(node).then_some(found)
        })?;
        Some(self.sessions_at(node, i128::from(gap) * SECOND, members, times))
    }

    fn sessions_at(
        &self,
        node: NodeId,
        gap: i128,
        members: NodeId,
        times: NodeId,
    ) -> Result<Finality, Never> {
        let refuse = |node: NodeId, why: &str| {
            let why = why.to_string();
            Err(Never { why, node })
        };
        let group = self.group_of(members);
        let input = group.and_then(|group| match self.plan.kind(group) {
            NodeKind::GroupBy { input, .. } => Some(*input),
            _ => None,
        });
        // Rows filtered or projected are still the log's rows, each by itself.
        let rows = input.and_then(|input| self.rows_of(input));
        let anchor = rows.and_then(|rows| self.view.reads.sources.get(&rows).copied());
        let (Some(group), Some(anchor)) = (group, anchor) else {
            return refuse(
                node,
                "sessions are final where they are of a group of a source's rows",
            );
        };
        if self
            .view
            .sources
            .iter()
            .enumerate()
            .any(|(at, s)| at != anchor.0 && s.motion.changes())
        {
            return refuse(
                node,
                "sessions beside another source that changes are not final here",
            );
        }
        let time = self.exact(times);
        if !time.is_some_and(|t| t.source == anchor && t.low == 0 && t.via.is_none()) {
            return refuse(
                node,
                "sessions are final where 'at:' is the source's event time",
            );
        }
        self.scanned(rows.expect("the log's rows"), anchor)?;
        self.only_sessions_read(group, node)?;

        // Nothing else gives rows from more than a row of the log: one node of
        // sessions, and no list of the log read apart from them.
        self.axes(true)?;
        for &other in &self.view.order {
            let apart = match self.plan.kind(other) {
                NodeKind::Apply {
                    operation: Operation::Sessions { .. },
                    ..
                } => other != node && self.changes(other),
                NodeKind::Match { target, .. } => self.changes(*target),
                _ => false,
            };
            if apart {
                return refuse(other, "this reads the log apart from the sessions");
            }
        }

        // The rows are the sessions, one after another.
        let mut at = self.view.root;
        loop {
            match self.plan.kind(at) {
                NodeKind::Flatten { input } if self.of_sessions(*input, node) => break,
                NodeKind::Filter { input, .. } | NodeKind::Projection { input, .. } => at = *input,
                _ => {
                    return refuse(
                        self.view.root,
                        "a row of this is of a group, which never closes: flatten the sessions",
                    )
                }
            }
        }
        // Until then each session is read by itself: the sessions of a group
        // never all come.
        let NodeKind::Apply { depth, .. } = self.plan.kind(node) else {
            panic!("not sessions");
        };
        let held = self.held(node, *depth, &[at]);
        for &other in held.keys().filter(|&&other| other != node) {
            if self.gathers(other, &held) {
                return refuse(
                    other,
                    "this reads the sessions of a group together, which never all come",
                );
            }
        }

        let (field, _) = self.event_time(anchor).expect("an event time");
        Ok(Finality::Watermark(Until {
            anchor,
            field: field.to_string(),
            groups: None,
            matched: Vec::new(),
            sessions: Some(Sessions { node, times, gap }),
        }))
    }

    /// The node of a source's rows that `node` keeps or drops, or gives a
    /// value each.
    fn rows_of(&self, node: NodeId) -> Option<NodeId> {
        if self.view.reads.sources.contains_key(&node) {
            return Some(node);
        }
        match self.plan.kind(node) {
            NodeKind::Filter { input, .. } => self.rows_of(*input),
            NodeKind::Projection {
                input,
                value,
                depth: 1,
            } if list_depth(self.plan.ty(*value)) == 1 => self.rows_of(*input),
            _ => None,
        }
    }

    /// Whether the rows of `node`, innermost, are those of the sessions of
    /// `sessions` or of their rows.
    fn of_sessions(&self, node: NodeId, sessions: NodeId) -> bool {
        let of = |input: &NodeId| self.of_sessions(*input, sessions);
        let depth = |node: NodeId| list_depth(self.plan.ty(node));
        node == sessions
            || match self.plan.kind(node) {
                // The innermost list is the value's where it has one of its
                // own, and else the input's.
                NodeKind::Projection {
                    input,
                    value,
                    depth: kept,
                } => match depth(*value) > *kept {
                    true => of(value),
                    false => of(input),
                },
                NodeKind::Filter { input, .. } => of(input),
                NodeKind::FieldAccess {
                    producer,
                    field_name,
                } => match self.field_node(*producer, field_name) {
                    Some(field) => of(&field) || depth(field) == depth(*producer) && of(producer),
                    None => of(producer),
                },
                // A struct per session, or per row of one.
                NodeKind::Struct { fields } => {
                    depth(node) >= depth(sessions) && fields.iter().any(|(_, field)| of(field))
                }
                _ => false,
            }
    }

    /// Refuses a query that reads a group's members other than as sessions:
    /// the group stays open, so that what reads it all is never final.
    fn only_sessions_read(&self, group: NodeId, sessions: NodeId) -> Result<(), Never> {
        let mut members = BTreeSet::new();
        let mut holds = BTreeSet::from([group]);
        let refuse = |node: NodeId| {
            let why = "this reads all of a group's rows, or all the rows, which never all come: \
                       read them through the sessions"
                .to_string();
            Err(Never { why, node })
        };
        for &node in &self.view.order {
            let kind = self.plan.kind(node);
            let children: Vec<NodeId> = slots(kind).iter().map(|slot| slot.child).collect();
            let held = |c: &NodeId| members.contains(c) || holds.contains(c);
            match kind {
                _ if node == group || node == sessions => {}
                NodeKind::FieldAccess {
                    producer,
                    field_name,
                } => {
                    let value = field_name == "value" && *producer == group;
                    let field = self.field_node(*producer, field_name);
                    let of_field = field.is_some_and(|f| members.contains(&f));
                    if value || of_field || members.contains(producer) {
                        members.insert(node);
                    }
                }
                NodeKind::Struct { .. } => {
                    if children.iter().any(held) {
                        holds.insert(node);
                    }
                }
                // A donor gives only its rows.
                NodeKind::Lift { producer, .. } if !held(producer) => {}
                NodeKind::Projection { value, .. } if !held(value) => {}
                NodeKind::Aggregate { .. } if self.plan.context_depth(node) == 0 => {
                    return refuse(node);
                }
                NodeKind::Apply {
                    operation:
                        Operation::Sort { .. }
                        | Operation::Slice { .. }
                        | Operation::Distinct
                        | Operation::Union { .. },
                    depth: 0,
                    ..
                } => return refuse(node),
                _ => {
                    if children.iter().any(held) {
                        return refuse(node);
                    }
                }
            }
        }
        let root = self.view.root;
        match members.contains(&root) || holds.contains(&root) {
            true => refuse(root),
            false => Ok(()),
        }
    }

    fn finality(&self) -> Result<Finality, Never> {
        let root = self.view.root;
        let list = matches!(self.plan.ty(root).kind, Kind::List(_));
        if !list {
            let why = "the result is one value, not rows".to_string();
            return Err(Never { why, node: root });
        }
        let motion: &Motion = &self.view.motions[root.index()];
        let still = !motion.changes();
        let come = motion.only_come() && !motion.rows().anywhere;
        if still || come || self.first_of_groups() {
            return Ok(Finality::Arrival);
        }
        if let Some(found) = self.sessions() {
            return found;
        }
        let axes = self.axes(false)?;
        let (anchor, groups) = match axes[root.index()] {
            Some(Axis::Rows(source)) => (source, None),
            Some(Axis::Groups(source, group)) => (source, Some(group)),
            None => return Ok(Finality::Arrival),
        };
        let matched = self.matches(anchor)?;
        let groups = groups.map(|group| {
            let NodeKind::GroupBy { key, .. } = self.plan.kind(group) else {
                panic!("not a group");
            };
            let window = self.window_field(*key, anchor);
            let (at, span, low) = window.expect("a window the axes found");
            (group, at, span, low)
        });
        let (field, _) = self.event_time(anchor).expect("an event time");
        Ok(Finality::Watermark(Until {
            sessions: None,
            anchor,
            field: field.to_string(),
            groups,
            matched,
        }))
    }
}

impl View {
    /// The node of the plan given that says which window a row of a result of
    /// groups is in.
    pub(crate) fn window_node(&self, until: &Until) -> Option<NodeId> {
        let (group, field, ..) = until.groups?;
        let NodeKind::GroupBy { key, .. } = self.plan.kind(group) else {
            return None;
        };
        let NodeKind::Struct { fields } = self.plan.kind(*key) else {
            return None;
        };
        Some(self.from[fields[field].1.index()])
    }

    /// The name of a source.
    pub(crate) fn source_name(&self, source: SourceId) -> &str {
        &self.sources[source.0].name
    }

    /// When the rows of the result are final.
    pub fn finality(&self) -> Finality {
        let analysis = Analysis {
            view: self,
            plan: &self.plan,
        };
        analysis.finality().unwrap_or_else(|never| {
            let node = self.from[never.node.index()];
            Finality::Never(Never { node, ..never })
        })
    }
}
