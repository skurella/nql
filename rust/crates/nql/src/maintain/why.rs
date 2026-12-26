//! Why a value of a view is what it is: the source rows it was made of, and the
//! fields that chose them.
//!
//! **Made of** is traced from the value's path down the plan to the sources: a
//! rule that shows another node's value is followed there
//! ([`forward`](super::rules::Rule::forward)), and one that computes its own
//! says what is behind it ([`behind`](super::rules::Rule::behind)). It gives
//! rows by their ids, and which of their fields.
//!
//! **Chosen by** is read off the plan: the fields that say which rows the lists
//! on the way have ([`chooses`](super::rules::Rule::chooses): a predicate, the
//! keys of a match, a group or a sort). A change of one of these, in any row,
//! can bring another row in; so fields, not rows, are named.
//!
//! So a change of a field that neither names leaves the value as it is.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::lookup::{extend, navigate, way, Look, Resolved};
use super::rules::{At, Forward};
use super::sources::SourceId;
use super::tables::When;
use super::view::View;
use crate::change::{Held, Key, Step};
use crate::error::ExecutionError;
use crate::plan::node::{NodeId, NodeKind};
use crate::plan::slots::slots;
use crate::types::element::Kind;
use crate::types::ty::{element_of, list_depth, NqlType};
use crate::types::value::{format_literal, Value};

/// Why a value is what it is.
#[derive(Clone, Debug)]
pub struct Why {
    pub value: Held,
    pub ty: NqlType,
    /// Per source, the rows the value is made of.
    pub made_of: Vec<Used>,
    /// Per source, the fields that chose what it is made of.
    pub chosen_by: Vec<Chosen>,
    /// The rows of sources that the path goes through, which are there for it.
    pub through: Vec<(SourceId, Key)>,
    /// The fields the path names.
    pub fields: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Used {
    pub source: SourceId,
    pub name: String,
    /// The type of one row.
    pub row: NqlType,
    /// Whether the rows' ids are the source's names for them, such as a
    /// primary key, and not where they were when it was read.
    pub named: bool,
    pub rows: Vec<UsedRow>,
}

#[derive(Clone, Debug)]
pub struct UsedRow {
    /// None for a source that is not a list.
    pub id: Option<Key>,
    pub value: Held,
    /// The fields read into the value, a field of a field as `a.b`, or `*` for
    /// the whole row; none for a row that counts by being there.
    pub fields: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Chosen {
    pub source: SourceId,
    pub name: String,
    /// The fields; `*` for the whole row.
    pub fields: Vec<String>,
}

/// The rows of each source the value is made of, with their fields.
type Rows = BTreeMap<SourceId, BTreeMap<Option<Key>, BTreeSet<String>>>;

/// What a value is made of, as a rule says it: a node's value at a path, and
/// whether it is made of the value there or only of its being there.
pub(crate) enum Behind {
    Value(NodeId, Vec<Step>),
    There(NodeId, Vec<Step>),
}

/// How a node's value at a path was traced.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Seen {
    Value,
    /// Its being there, for a count.
    Counted,
    /// Its being there, for the path.
    Passed,
}

struct Tracer<'v> {
    view: &'v View,
    look: Look<'v>,
    seen: HashSet<(NodeId, Vec<Step>, Seen)>,
    made: Rows,
    through: Rows,
    chosen: BTreeMap<SourceId, BTreeSet<String>>,
    /// The nodes whose fields are in `chosen`.
    read: HashSet<(NodeId, Vec<String>, bool)>,
}

impl Tracer<'_> {
    /// The type of `node`'s value at `path`.
    fn type_at(&self, node: NodeId, path: &[Step]) -> NqlType {
        let mut ty = self.view.plan.ty(node);
        for step in path {
            ty = match (step, &ty.kind) {
                (Step::Id(_), Kind::List(list)) => &list.item,
                (Step::Field(index), Kind::Struct(record)) => &record.fields[*index as usize].ty,
                // Inside a dynamic value: the value is followed whole.
                _ => return ty.clone(),
            };
        }
        ty.clone()
    }

    /// The names of the fields on `path` of `node`'s value.
    fn names(&self, node: NodeId, path: &[Step]) -> Vec<String> {
        let fields = (0..path.len()).filter_map(|at| {
            let Step::Field(index) = path[at] else {
                return None;
            };
            match self.type_at(node, &path[..at]).kind {
                Kind::Struct(record) => Some(record.fields[index as usize].name.clone()),
                _ => None,
            }
        });
        fields.collect()
    }

    /// What the value of `node` at `path` is made of.
    fn value(&mut self, node: NodeId, path: &[Step]) {
        if !self.seen.insert((node, path.to_vec(), Seen::Value)) {
            return;
        }
        let rule = self.look.rule(node);
        for chooser in rule.chooses() {
            self.choose(chooser, &[], false);
        }
        for &source in rule.sources() {
            if rule.source().is_none() {
                self.whole(source);
            }
        }

        // A list or a struct is what its elements and fields are.
        let ty = self.type_at(node, path);
        // Which elements a list has, also where it has none to say so; and
        // which a count counts.
        if matches!(ty.kind, Kind::List(_)) {
            let fields = self.names(node, path);
            self.choose(node, &fields, true);
        }
        if let NodeKind::Aggregate { signature, .. } = self.view.plan.kind(node) {
            if signature.declared_by.name() == "count" {
                self.choose(node, &[], false);
            }
        }
        if self.look.absent(node, path, When::After).is_none() {
            match &ty.kind {
                Kind::List(_) => {
                    let ids = self.look.ids(node, path, When::After);
                    if ids.is_empty() {
                        self.there(node, path, false);
                    }
                    for (id, _) in ids {
                        // The list has it because its row is there.
                        let element = extend(path, &[Step::Id(id)]);
                        self.there(node, &element, true);
                        self.value(node, &element);
                    }
                    return;
                }
                Kind::Struct(record) if !record.fields.is_empty() => {
                    for index in 0..record.fields.len() {
                        let field = Step::Field(index as u32);
                        self.value(node, &extend(path, &[field]));
                    }
                    return;
                }
                _ => {}
            }
        }

        if let Some(source) = rule.source() {
            self.record(source, node, path, None);
            return;
        }
        match self.look.resolve(node, path, When::After) {
            Resolved::Above => {
                for &input in rule.inputs() {
                    self.value(input, path);
                }
            }
            Resolved::Absent(_) => {
                let row = &path[..rule.depth()];
                for &input in rule.inputs() {
                    self.value(input, row);
                }
            }
            Resolved::Forwarded(Forward::Value(to, path) | Forward::Shape(to, path)) => {
                self.value(to, &path);
            }
            Resolved::Own(rule, row, rest) => {
                let at = At { node, row: &row };
                for behind in rule.behind(at, &rest, &self.look) {
                    match behind {
                        Behind::Value(node, path) => self.value(node, &path),
                        Behind::There(node, path) => self.there(node, &path, true),
                    }
                }
            }
        }
    }

    /// What `node` is there at `path` by: for a row that is counted, or else
    /// one the path goes through.
    fn there(&mut self, node: NodeId, path: &[Step], counted: bool) {
        let seen = match counted {
            true => Seen::Counted,
            false => Seen::Passed,
        };
        if !self.seen.insert((node, path.to_vec(), seen)) {
            return;
        }
        let rule = self.look.rule(node);
        for chooser in rule.chooses() {
            self.choose(chooser, &[], false);
        }
        if let Some(source) = rule.source() {
            self.record(source, node, path, Some(counted));
            return;
        }
        for &source in rule.sources() {
            self.whole(source);
        }
        // The rows of a lift and of a projection are another list's.
        if let NodeKind::Lift { donor: rows, .. } | NodeKind::Projection { input: rows, .. } =
            self.view.plan.kind(node)
        {
            let ids = path.iter().take_while(|step| matches!(step, Step::Id(_)));
            let depth = ids.count().min(list_depth(self.view.plan.ty(*rows)));
            if depth > 0 {
                self.there(*rows, &path[..depth], counted);
            }
        }
        match self.look.resolve(node, path, When::After) {
            Resolved::Above => {
                if let Some(&input) = rule.inputs().first() {
                    self.there(input, path, counted);
                }
            }
            Resolved::Absent(_) => {}
            Resolved::Forwarded(Forward::Value(to, path) | Forward::Shape(to, path)) => {
                self.there(to, &path, counted);
            }
            Resolved::Own(rule, row, rest) => {
                if rest.is_empty() {
                    if let Some(&input) = rule.inputs().first() {
                        self.there(input, &way(&row), counted);
                    }
                    return;
                }
                let at = At { node, row: &row };
                for behind in rule.behind(at, &rest, &self.look) {
                    let (Behind::Value(node, path) | Behind::There(node, path)) = behind;
                    self.there(node, &path, counted);
                }
            }
        }
    }

    /// Notes the row of `source` that `path` of `node` is in, and the fields it
    /// goes to there; `there` says that only its being there counts, and
    /// whether it is counted.
    fn record(&mut self, source: SourceId, node: NodeId, path: &[Step], there: Option<bool>) {
        let mut ty = self.view.plan.ty(node);
        let mut id = None;
        let mut fields = Vec::new();
        // Whether it goes into a list that is no field's.
        let mut nested = false;
        for step in path {
            ty = match (step, &ty.kind) {
                (Step::Id(found), Kind::List(list)) => {
                    match id {
                        Some(_) => nested |= fields.is_empty(),
                        None => id = Some(found.clone()),
                    }
                    &list.item
                }
                (Step::Field(index), Kind::Struct(record)) => {
                    let field = &record.fields[*index as usize];
                    fields.push(field.name.as_str());
                    &field.ty
                }
                _ => break,
            };
        }
        // Every row of a list, where the path names none.
        let value = self.look.source(source, When::After);
        let ids: Vec<Option<Key>> = match (&id, value) {
            (None, Held::List(rows)) if fields.is_empty() => {
                rows.iter().map(|(id, _, _)| Some(id)).collect()
            }
            _ => vec![id],
        };
        let found = match there {
            Some(false) => &mut self.through,
            Some(true) | None => &mut self.made,
        };
        for id in ids {
            let kept = found.entry(source).or_default().entry(id).or_default();
            // A counted element of a list in a row is a matter of that list.
            match (fields.is_empty(), there) {
                (_, Some(false)) => {}
                // An element of a list that is no field's: the whole row.
                (true, _) if nested => {
                    kept.insert("*".to_string());
                }
                (false, _) => {
                    kept.insert(fields.join("."));
                }
                // A row whose value is read, and has no fields.
                (true, None) => {
                    kept.insert("*".to_string());
                }
                (true, _) => {}
            }
        }
    }

    /// Every field of every row of `source`.
    fn whole(&mut self, source: SourceId) {
        if let Held::List(rows) = self.look.source(source, When::After) {
            let found = self.made.entry(source).or_default();
            for (id, _, _) in rows.iter() {
                found.entry(Some(id)).or_default().insert("*".to_string());
            }
        }
        self.chosen
            .entry(source)
            .or_default()
            .insert("*".to_string());
    }

    /// How many of the fields `path` of a source's rows go to its last list.
    fn through_lists(&self, source: NodeId, path: &[String]) -> usize {
        let mut ty = element_of(self.view.plan.ty(source));
        let mut through = 0;
        for (at, name) in path.iter().enumerate() {
            let record = element_of(ty).kind.as_struct();
            let field = record.and_then(|r| r.field_index(name).map(|i| &r.fields[i]));
            let Some(field) = field else {
                break;
            };
            ty = &field.ty;
            if matches!(ty.kind, Kind::List(_)) {
                through = at + 1;
            }
        }
        through
    }

    /// Adds to `chosen` the source fields that the field `path` of `node` is
    /// computed from; with `members`, only those that say which rows there
    /// are, not what is in them.
    fn choose(&mut self, node: NodeId, path: &[String], members: bool) {
        if !self.read.insert((node, path.to_vec(), members)) {
            return;
        }
        if let Some(&source) = self.view.reads.sources.get(&node) {
            // Which rows a source has is no field's matter; which elements a
            // list in a row has is that list's.
            let path = match members {
                true => &path[..self.through_lists(node, path)],
                false => path,
            };
            // The elements of a row that is a list are the row's matter.
            let rows_are_lists = match &self.view.plan.ty(node).kind {
                Kind::List(list) => matches!(list.item.kind, Kind::List(_)),
                _ => false,
            };
            let field = match path.is_empty() {
                true if members && !rows_are_lists => return,
                true => "*".to_string(),
                false => path.join("."),
            };
            self.chosen.entry(source).or_default().insert(field);
            return;
        }
        let under = |name: &str| {
            let mut under = vec![name.to_string()];
            under.extend_from_slice(path);
            under
        };
        match self.view.plan.kind(node) {
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => self.choose(*producer, &under(field_name), members),
            NodeKind::Struct { fields } => {
                let named = path.split_first().and_then(|(name, rest)| {
                    let found = fields.iter().find(|(field, _)| field == name);
                    found.map(|(_, value)| (*value, rest))
                });
                match named {
                    Some((value, rest)) => self.choose(value, rest, members),
                    None => {
                        for (_, value) in fields {
                            self.choose(*value, &[], members);
                        }
                    }
                }
            }
            // Their elements are the donor's and the input's.
            NodeKind::Lift {
                producer, donor, ..
            } => {
                self.choose(*producer, path, members);
                self.choose(*donor, &[], true);
            }
            NodeKind::Projection { input, value, .. } => {
                self.choose(*value, path, members);
                self.choose(*input, &[], true);
            }
            NodeKind::Filter { input, predicate } => {
                self.choose(*input, path, members);
                self.choose(*predicate, &[], false);
            }
            NodeKind::Match { target, on, .. } => {
                self.choose(*target, path, members);
                for &(target, donor) in on {
                    self.choose(target, &[], false);
                    self.choose(donor, &[], false);
                }
            }
            NodeKind::GroupBy { input, key } => match path.split_first() {
                Some((first, rest)) if first == "key" => self.choose(*key, rest, false),
                Some((first, rest)) if first == "value" => {
                    self.choose(*input, rest, members);
                    self.choose(*key, &[], false);
                }
                _ => {
                    self.choose(*input, &[], members);
                    self.choose(*key, &[], false);
                }
            },
            // A count is of the rows there are.
            NodeKind::Aggregate { signature, operand } => {
                let counts = signature.declared_by.name() == "count";
                // `single(…).years` asks which years there are.
                let path = if members && !counts { path } else { &[] };
                self.choose(*operand, path, members || counts);
            }
            kind => {
                // Which elements there are may be a field's matter through a
                // function, as `single(…).years`.
                let path = if members { path } else { &[] };
                for slot in slots(kind) {
                    self.choose(slot.child, path, members);
                }
            }
        }
    }
}

impl View {
    /// Why the value at `path` of the result is what it is, after the last
    /// step, for a view that keeps the whole result and every node's rows
    /// (`every_node`): a view otherwise drops what no change will ask for. The
    /// path's ids must be there (see [`View::path`]).
    pub fn why(&self, path: &[Step]) -> Why {
        assert!(self.options.whole, "a view made without its whole value");
        assert!(self.options.every_node, "a view that drops rows");
        assert!(self.steps > 0, "a view has no value before its first step");
        let mut tracer = Tracer {
            view: self,
            look: self.look(),
            seen: HashSet::new(),
            made: BTreeMap::new(),
            through: BTreeMap::new(),
            chosen: BTreeMap::new(),
            read: HashSet::new(),
        };
        // The rows the path goes through, then the value.
        for (at, step) in path.iter().enumerate() {
            if matches!(step, Step::Id(_)) {
                let fields = tracer.names(self.root, &path[..at]);
                tracer.choose(self.root, &fields, true);
                tracer.there(self.root, &path[..=at], false);
            }
        }
        tracer.value(self.root, path);
        let value = tracer.look.get(self.root, path, When::After);
        let ty = tracer.type_at(self.root, path);
        let fields = tracer.names(self.root, path);

        let Tracer {
            mut made,
            through,
            chosen,
            look,
            ..
        } = tracer;
        // The rows the path only goes through: nothing of theirs is read.
        let mut passed = Vec::new();
        for (source, rows) in through {
            for id in rows.into_keys().flatten() {
                let among = made.entry(source).or_default();
                match among.get(&Some(id.clone())) {
                    Some(fields) if !fields.is_empty() => continue,
                    _ => among.remove(&Some(id.clone())),
                };
                passed.push((source, id));
            }
        }
        made.retain(|_, rows| !rows.is_empty());
        let made_of = made
            .into_iter()
            .map(|(source, rows)| {
                let state = &self.sources[source.0];
                let whole = look.source(source, When::After);
                let row = match &state.ty.kind {
                    Kind::List(list) => (*list.item).clone(),
                    _ => state.ty.clone(),
                };
                let mut rows: Vec<(Option<Key>, UsedRow)> = rows
                    .into_iter()
                    .map(|(id, fields)| {
                        let (place, value) = match (&id, whole) {
                            (Some(id), Held::List(rows)) => {
                                let value = rows.get(id).expect("a row that was read");
                                (rows.place(id), value.clone())
                            }
                            _ => (None, whole.clone()),
                        };
                        let row = UsedRow {
                            id,
                            value,
                            fields: fields.into_iter().collect(),
                        };
                        (place, row)
                    })
                    .collect();
                rows.sort_by(|a, b| a.0.cmp(&b.0));
                Used {
                    source,
                    name: state.name.clone(),
                    row,
                    named: state.info(source).feed.is_some(),
                    rows: rows.into_iter().map(|(_, row)| row).collect(),
                }
            })
            .collect();
        let chosen_by = chosen
            .into_iter()
            .map(|(source, fields)| Chosen {
                source,
                name: self.sources[source.0].name.clone(),
                fields: fields.into_iter().collect(),
            })
            .collect();
        Why {
            value,
            ty,
            made_of,
            chosen_by,
            through: passed,
            fields,
        }
    }

    /// The path a user writes, as `ann.orders[0].total`: at a struct the name
    /// of a field; at a list the id of an element, as a change shows it,
    /// `[n]` for the one at position n, or `[name=ann]` for the first whose
    /// field is that.
    pub fn path(&self, text: &str) -> Result<Vec<Step>, ExecutionError> {
        assert!(self.options.whole, "a view made without its whole value");
        assert!(self.steps > 0, "a view has no value before its first step");
        let fail = |message: String| Err(ExecutionError(message));
        let look = self.look();
        let mut path: Vec<Step> = Vec::new();
        let mut value = look.get(self.root, &way(&[]), When::After);
        let mut ty = self.plan.ty(self.root).clone();
        for segment in segments(text)? {
            if matches!(value, Held::Value(Value::Null | Value::Error(_))) {
                let was = if value.is_null() { "null" } else { "an error" };
                return fail(format!(
                    "nothing at '{}': what is before it is {was}",
                    segment.text()
                ));
            }
            let step = match (&value, &ty.kind) {
                (Held::Struct(_), Kind::Struct(record)) => {
                    let name = segment.text();
                    let Some(index) = record.field_index(name) else {
                        return fail(format!("no field '{name}'"));
                    };
                    Step::Field(index as u32)
                }
                (Held::List(rows), Kind::List(list)) => {
                    let found = match &segment {
                        Segment::Bare(name) => rows.iter().find(|(id, _, _)| id_text(id) == *name),
                        Segment::Bracket(inner) => match inner.split_once('=') {
                            None => {
                                let Ok(position) = inner.trim().parse::<usize>() else {
                                    return fail(format!("[{inner}] is no position"));
                                };
                                rows.iter().nth(position)
                            }
                            Some((field, wanted)) => {
                                let record = element_of(&list.item).kind.as_struct();
                                let index = record.and_then(|r| r.field_index(field.trim()));
                                let Some(index) = index else {
                                    return fail(format!("no field '{}'", field.trim()));
                                };
                                let wanted = wanted.trim().trim_matches('"');
                                rows.iter().find(|(_, _, row)| match row {
                                    Held::Struct(fields) => {
                                        text_of(&fields[index].to_value()) == wanted
                                    }
                                    _ => false,
                                })
                            }
                        },
                    };
                    match found {
                        Some((id, _, _)) => Step::Id(id),
                        None => {
                            let ids: Vec<String> =
                                rows.iter().take(5).map(|(id, _, _)| id_text(&id)).collect();
                            return fail(format!(
                                "no element '{}' in a list of {} ({}{})",
                                segment.text(),
                                rows.len(),
                                ids.join(", "),
                                if rows.len() > 5 { ", …" } else { "" },
                            ));
                        }
                    }
                }
                _ => return fail(format!("nothing is under '{}'", segment.text())),
            };
            value = navigate(&value, std::slice::from_ref(&step)).clone();
            ty = match (&step, &ty.kind) {
                (Step::Id(_), Kind::List(list)) => (*list.item).clone(),
                (Step::Field(index), Kind::Struct(record)) => {
                    record.fields[*index as usize].ty.clone()
                }
                _ => unreachable!("a step that was taken"),
            };
            path.push(step);
        }
        Ok(path)
    }
}

/// One part of a path as written.
enum Segment {
    Bare(String),
    Bracket(String),
}

impl Segment {
    fn text(&self) -> &str {
        match self {
            Segment::Bare(text) | Segment::Bracket(text) => text,
        }
    }
}

/// The parts of a path: names and ids between dots, a name in backticks as it
/// is, and `[…]`.
fn segments(text: &str) -> Result<Vec<Segment>, ExecutionError> {
    let fail = || Err(ExecutionError(format!("not a path: {text}")));
    let mut segments = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (segment, after) = if let Some(inside) = rest.strip_prefix('[') {
            let Some(end) = inside.find(']') else {
                return fail();
            };
            (
                Segment::Bracket(inside[..end].to_string()),
                &inside[end + 1..],
            )
        } else if let Some(inside) = rest.strip_prefix('`') {
            let Some(end) = inside.find('`') else {
                return fail();
            };
            (Segment::Bare(inside[..end].to_string()), &inside[end + 1..])
        } else {
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            if end == 0 {
                return fail();
            }
            (Segment::Bare(rest[..end].to_string()), &rest[end..])
        };
        segments.push(segment);
        rest = after.strip_prefix('.').unwrap_or(after);
    }
    Ok(segments)
}

/// A value as a path writes it: a text without its quotes.
fn text_of(value: &Value) -> String {
    match value {
        Value::Text(text) => text.to_string(),
        Value::Null => "null".to_string(),
        Value::Struct(_) | Value::List(_) | Value::Object(_) | Value::Error(_) => String::new(),
        other => format_literal(other),
    }
}

/// An id as a path writes it; the parts of one of several with commas.
pub fn id_text(id: &Key) -> String {
    let values = id
        .components()
        .iter()
        .flat_map(Key::decode)
        .collect::<Vec<_>>();
    let parts: Vec<String> = values.iter().map(text_of).collect();
    parts.join(",")
}
