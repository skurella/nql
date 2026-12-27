//! Matches in place of work that pairs every row with every row.
//!
//! `matches` takes a filter over a list repeated for each row of a context,
//! as `customers.{c: it, mine: orders[customer_id = c.id]}`, and matches the
//! list's rows to the context's by the equalities of its predicate, without
//! repeating the list. `links_as_matches` makes each relational link's read a
//! match of all the rows of its target.
//!
//! A rewrite gives a new plan, since a node's children come before it: every
//! node of the old one is in it, those no longer read included.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::package::LinkDef;
use crate::package::Request;
use crate::plan::node::{Compared, MatchRows, NodeId, NodeKind, Plan, Within};
use crate::plan::slots::{map_children, post_order, slots};
use crate::types::cardinality::{same_alignment, same_cardinality, Alignment, Axis, Minted};
use crate::types::domain::Domain;
use crate::types::element::{Kind, PrimitiveType};
use crate::types::ty::{
    cardinality_of, effective_field_type, element_kind, element_of, list_depth, same_kind_with,
    struct_element, wrap, NqlType,
};
use crate::types::value::Value;

/// A rewritten plan, and how its nodes relate to those of the plan given.
pub struct Rewritten {
    pub plan: Plan,
    pub root: NodeId,
    /// For each node of the plan given, the node that now gives its value.
    pub moved: Vec<NodeId>,
    /// For each node of `plan`, the node of the plan given that it stands for.
    pub from: Vec<NodeId>,
    /// For each `Match` made from a filter, the equalities of the filter that
    /// it matches by, which are still in `plan`.
    pub equalities: HashMap<NodeId, Vec<NodeId>>,
}

/// A plan being rewritten: the new one so far.
pub(super) struct Rewrite {
    pub(super) plan: Plan,
    from: Vec<NodeId>,
    /// The field reads `lifted_out` makes, each once.
    pub(super) fields: HashMap<(NodeId, String), NodeId>,
    equalities: HashMap<NodeId, Vec<NodeId>>,
}

impl Rewrite {
    /// Adds a node that stands for the node `from` of the plan given.
    pub(super) fn add(&mut self, kind: NodeKind, output_type: NqlType, from: NodeId) -> NodeId {
        let id = self.plan.add(kind, output_type);
        self.from.push(from);
        id
    }

    /// As `add`, standing for what the node `of` of the new plan stands for.
    pub(super) fn add_like(&mut self, kind: NodeKind, output_type: NqlType, of: NodeId) -> NodeId {
        let from = self.origin(of);
        self.add(kind, output_type, from)
    }

    /// The node of the plan given that `node` of the new one stands for.
    pub(super) fn origin(&self, node: NodeId) -> NodeId {
        self.from[node.index()]
    }
}

/// Copies `plan`, node by node, letting `replace` give another node for one
/// that `root` needs.
pub(super) fn rewrite(
    plan: &Plan,
    root: NodeId,
    mut replace: impl FnMut(&mut Rewrite, &NodeKind, &NqlType, NodeId) -> Option<NodeId>,
) -> Rewritten {
    let mut needed = vec![false; plan.len()];
    for id in post_order(plan, root) {
        needed[id.index()] = true;
    }
    let mut new = Rewrite {
        plan: Plan::new(),
        from: Vec::new(),
        fields: HashMap::new(),
        equalities: HashMap::new(),
    };
    let mut moved: Vec<NodeId> = Vec::with_capacity(plan.len());
    // The decimals a literal was written with stay with it.
    for (index, node) in plan.nodes.iter().enumerate() {
        let id = NodeId(u32::try_from(index).expect("a plan's node"));
        let kind = map_children(&node.kind, &mut |child| moved[child.index()]);
        let replaced = match needed[index] {
            true => replace(&mut new, &kind, &node.output_type, id),
            false => None,
        };
        let node = replaced.unwrap_or_else(|| new.add(kind, node.output_type.clone(), id));
        if let Some(written) = plan.written.get(&id) {
            new.plan.written.insert(node, *written);
        }
        moved.push(node);
    }
    Rewritten {
        root: moved[root.index()],
        plan: new.plan,
        moved,
        from: new.from,
        equalities: new.equalities,
    }
}

// --- Filters -------------------------------------------------------------------

/// Makes each filter by equality over a list lifted to a context a `Match` of
/// the list's rows to the context's, followed by a filter of the rest of its
/// predicate. What is left of the predicate is evaluated only on the rows that
/// match, so an error it would give on another row no longer appears.
pub fn matches(plan: &Plan, root: NodeId) -> Rewritten {
    let alone = read_once_by_filter(plan, root);
    let mut targets = Targets::default();
    rewrite(plan, root, |new, kind, output_type, id| {
        let NodeKind::Filter { input, predicate } = *kind else {
            return None;
        };
        if alone.contains(&id) {
            return bounded_link(new, &mut targets, input, predicate, output_type, id);
        }
        match_filter(new, input, predicate, output_type, id)
    })
}

/// The filters of a link's rows where the filter and its predicate are all
/// that reads them, so that the link may give the filter fewer.
fn read_once_by_filter(plan: &Plan, root: NodeId) -> HashSet<NodeId> {
    let reachable = post_order(plan, root);
    let mut found = HashSet::new();
    for &id in &reachable {
        let NodeKind::Filter { input, predicate } = *plan.kind(id) else {
            continue;
        };
        let linked = matches!(
            plan.kind(input),
            NodeKind::Link { .. }
                | NodeKind::Match {
                    rows: MatchRows::Linked(_),
                    within: None,
                    ..
                }
        );
        if !linked || input == root {
            continue;
        }
        // The rows, and what is computed from them for the predicate.
        let mut own = HashSet::from([input]);
        let mut cone = post_order(plan, predicate);
        cone.sort_unstable();
        for &node in &cone {
            if slots(plan.kind(node))
                .iter()
                .any(|s| own.contains(&s.child))
            {
                own.insert(node);
            }
        }
        let inside: HashSet<NodeId> = cone.iter().copied().chain([id]).collect();
        let outside = reachable.iter().filter(|node| !inside.contains(node));
        let mut read = outside.flat_map(|&node| slots(plan.kind(node)));
        if !read.any(|slot| own.contains(&slot.child)) {
            found.insert(id);
        }
    }
    found
}

/// The filter of the rows of the link `input`, a `Link` or a `Match` of one,
/// with the bounds its predicate puts on them given to the match: a link that
/// reads its whole target in any case becomes one. None where the predicate
/// bounds nothing.
fn bounded_link(
    new: &mut Rewrite,
    targets: &mut Targets,
    input: NodeId,
    predicate: NodeId,
    output_type: &NqlType,
    filter: NodeId,
) -> Option<NodeId> {
    let (target, donor, depth, on, rows) = match new.plan.kind(input).clone() {
        NodeKind::Link {
            producer,
            link,
            request,
        } => {
            let to_many = matches!(link.ty.kind, Kind::List(_));
            if !to_many || link.to.is_empty() || asks(&request) || link.reader.seeks_keys() {
                return None;
            }
            let (target, on) = targets.pairs(new, producer, &link, filter);
            let depth = list_depth(new.plan.ty(producer));
            (target, producer, depth, on, MatchRows::Linked(link))
        }
        NodeKind::Match {
            target,
            donor,
            depth,
            on,
            rows,
            ..
        } => (target, donor, depth, on, rows),
        _ => return None,
    };

    let repeated = Repeated {
        target,
        donor,
        zip_depth: 0,
        depth,
    };
    let lifted = Lifted::of(new, input, repeated, predicate)?;
    let predicate = lifted.predicate;
    let mut conjuncts = Vec::new();
    all_conjuncts(&new.plan, predicate, &mut conjuncts);
    let within = within(new, &lifted, &conjuncts)?;
    let kind = NodeKind::Match {
        target,
        donor,
        zip_depth: 0,
        depth,
        on,
        within: Some(within),
        rows,
    };
    let ty = new.plan.ty(input).clone();
    let matched = new.add_like(kind, ty, input);

    // The predicate again, over the bounded rows.
    let mut again = HashMap::from([(input, matched)]);
    let mut cone = post_order(&new.plan, predicate);
    cone.sort_unstable();
    for node in cone {
        if node == input || !lifted.dependent.contains(&node) {
            continue;
        }
        let kind = map_children(new.plan.kind(node), &mut |child| {
            again.get(&child).copied().unwrap_or(child)
        });
        let ty = new.plan.ty(node).clone();
        let done = new.add_like(kind, ty, node);
        again.insert(node, done);
    }
    let kind = NodeKind::Filter {
        input: matched,
        predicate: again.get(&predicate).copied().unwrap_or(predicate),
    };
    Some(new.add_like(kind, output_type.clone(), filter))
}

/// Which rows an expression is computed from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Target,
    Donor,
    /// Neither: literals.
    Constant,
}

/// A list repeated for each row of a context: what a lift of `target` to
/// `donor` gives.
#[derive(Clone, Copy)]
struct Repeated {
    target: NodeId,
    donor: NodeId,
    zip_depth: usize,
    depth: usize,
}

/// The value of `node` as a repeated list, where it is one: a lift, a field
/// of a repeated struct, or a filter of a repeated list by a predicate of its
/// own rows alone.
fn repeated(new: &mut Rewrite, node: NodeId) -> Option<Repeated> {
    match new.plan.kind(node).clone() {
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } => Some(Repeated {
            target: producer,
            donor,
            zip_depth,
            depth,
        }),
        // The field of each row, repeated.
        NodeKind::FieldAccess {
            producer,
            field_name,
        } => {
            let below = repeated(new, producer)?;
            let rows_type = new.plan.ty(below.target);
            let field = &struct_element(rows_type).get_field(&field_name).ty;
            let ty = effective_field_type(field, rows_type);
            let kind = NodeKind::FieldAccess {
                producer: below.target,
                field_name,
            };
            let target = new.add_like(kind, ty, node);
            Some(Repeated { target, ..below })
        }
        // The list filtered once, then repeated.
        NodeKind::Filter { input, predicate } => {
            let below = repeated(new, input)?;
            let lifted = Lifted::of(new, input, below, predicate)?;
            let side = side(&new.plan, &lifted, lifted.predicate)?;
            if side == Side::Donor {
                return None;
            }
            let predicate = unlift(new, &lifted, lifted.predicate, Side::Target);
            let mut cardinality = cardinality_of(new.plan.ty(below.target));
            cardinality[below.zip_depth] = Axis::new(
                cardinality_of(new.plan.ty(node))[below.depth]
                    .alignment
                    .clone(),
                cardinality[below.zip_depth].optional,
            );
            let element = element_of(new.plan.ty(below.target)).clone();
            let kind = NodeKind::Filter {
                input: below.target,
                predicate,
            };
            let target = new.add_like(kind, wrap(element, &cardinality), node);
            Some(Repeated { target, ..below })
        }
        _ => None,
    }
}

/// A filter of a repeated list, and its predicate.
struct Lifted {
    /// The repeated list: the filter's input.
    input: NodeId,
    /// The predicate, with what it lifts to the outer rows alone lifted to
    /// the donor's.
    predicate: NodeId,
    target: NodeId,
    donor: NodeId,
    zip_depth: usize,
    depth: usize,
    /// The alignment of the rows filtered.
    rows: Alignment,
    /// The nodes of the predicate that depend on the input, and the input.
    dependent: HashSet<NodeId>,
}

impl Lifted {
    /// The filter of `input`, which is `repeated`, by `predicate`, where it
    /// filters the list's own rows one by one.
    fn of(
        new: &mut Rewrite,
        input: NodeId,
        repeated: Repeated,
        predicate: NodeId,
    ) -> Option<Lifted> {
        let Repeated {
            target,
            donor,
            zip_depth,
            depth,
        } = repeated;
        if list_depth(new.plan.ty(predicate)) != depth + 1 {
            return None;
        }
        let predicate = anchor_outer(new, input, donor, depth, predicate);
        let mut dependent = HashSet::from([input]);
        let mut cone = post_order(&new.plan, predicate);
        cone.sort_unstable();
        for &node in &cone {
            let reads = slots(new.plan.kind(node));
            if reads.iter().any(|slot| dependent.contains(&slot.child)) {
                dependent.insert(node);
            }
        }
        let lifted = Lifted {
            input,
            predicate,
            target,
            donor,
            zip_depth,
            depth,
            rows: cardinality_of(new.plan.ty(input))[depth].alignment.clone(),
            dependent,
        };
        // What depends on the rows is computed row by row: nothing folds them.
        let folded = cone
            .iter()
            .any(|&node| lifted.dependent.contains(&node) && !is_row(&new.plan, &lifted, node));
        (!folded).then_some(lifted)
    }
}

/// `predicate` with each lift to the rows of `input` that takes only its outer
/// axes, those before `depth`, made a lift to `donor`, which has them: a
/// literal among the donor's values is lifted so, and is none of the rows'.
fn anchor_outer(
    new: &mut Rewrite,
    input: NodeId,
    donor: NodeId,
    depth: usize,
    predicate: NodeId,
) -> NodeId {
    let mut cone = post_order(&new.plan, predicate);
    cone.sort_unstable();
    let mut anchored = HashMap::new();
    for node in cone {
        if node == input {
            continue;
        }
        let mut kind = map_children(new.plan.kind(node), &mut |child| {
            anchored.get(&child).copied().unwrap_or(child)
        });
        let mut changed = slots(new.plan.kind(node))
            .iter()
            .any(|slot| anchored.contains_key(&slot.child));
        if let NodeKind::Lift {
            donor: to,
            depth: axes,
            ..
        } = &mut kind
        {
            let outer = *to == input && *axes <= depth;
            if outer {
                *to = donor;
                changed = true;
            }
        }
        if changed {
            let ty = new.plan.ty(node).clone();
            anchored.insert(node, new.add_like(kind, ty, node));
        }
    }
    anchored.get(&predicate).copied().unwrap_or(predicate)
}

/// One equality of the predicate that rows can be matched by.
struct Equality {
    conjunct: NodeId,
    target: NodeId,
    donor: NodeId,
}

fn match_filter(
    new: &mut Rewrite,
    input: NodeId,
    predicate: NodeId,
    output_type: &NqlType,
    filter: NodeId,
) -> Option<NodeId> {
    let below = repeated(new, input)?;
    let lifted = Lifted::of(new, input, below, predicate)?;
    let Repeated {
        target,
        donor,
        zip_depth,
        depth,
    } = below;

    let predicate = lifted.predicate;

    // The conjuncts that pair a key of the target's rows with one of the
    // donor's, and the rest.
    let mut conjuncts = Vec::new();
    all_conjuncts(&new.plan, predicate, &mut conjuncts);
    let mut equalities = Vec::new();
    let mut rest = Vec::new();
    for conjunct in conjuncts {
        match equality(new, &lifted, conjunct) {
            Some(equality) => equalities.push(equality),
            None => rest.push(conjunct),
        }
    }

    // A match gives the list the error of a key even where another conjunct is
    // false, and none where another is null. So beside other conjuncts, or a
    // key that may be null, a key that can fail is left to them.
    let unknown = equalities
        .iter()
        .any(|equality| element_of(new.plan.ty(equality.conjunct)).optional);
    if !rest.is_empty() || (unknown && equalities.len() > 1) {
        equalities.retain(|equality| {
            let keys = [equality.target, equality.donor];
            let safe = keys.iter().all(|&key| cannot_fail(&new.plan, key));
            if !safe {
                rest.push(equality.conjunct);
            }
            safe
        });
    }
    if equalities.is_empty() {
        return None;
    }
    if !rest
        .iter()
        .all(|&node| rebuildable(&new.plan, &lifted, node))
    {
        return None;
    }

    // The match keeps the filter's alignment where it is all of the filter.
    let mut cardinality = cardinality_of(output_type);
    if !rest.is_empty() {
        cardinality[depth].alignment = Alignment::minted(Minted::Rows);
    }
    let kind = NodeKind::Match {
        target,
        donor,
        zip_depth,
        depth,
        on: equalities.iter().map(|e| (e.target, e.donor)).collect(),
        within: within(new, &lifted, &rest),
        rows: MatchRows::All,
    };
    let matched_type = wrap(element_of(output_type).clone(), &cardinality);
    let matched = new.add(kind, matched_type, filter);
    let conjuncts = equalities.iter().map(|e| e.conjunct).collect();
    new.equalities.insert(matched, conjuncts);
    if rest.is_empty() {
        return Some(matched);
    }

    // The rest of the predicate, over the matched rows.
    let alignment = cardinality[depth].alignment.clone();
    let mut rebuilt = HashMap::from([(input, matched)]);
    let rest: Vec<NodeId> = rest
        .iter()
        .map(|&node| rebuild(new, &lifted, node, &alignment, &mut rebuilt))
        .collect();
    let mut kept = rest[0];
    for &next in &rest[1..] {
        let NodeKind::Function { signature, .. } = new.plan.kind(predicate) else {
            unreachable!("several conjuncts are those of an `and`");
        };
        let kind = NodeKind::Function {
            signature: signature.clone(),
            arguments: vec![kept, next],
        };
        // Null where an operand may be.
        let optional = [kept, next]
            .iter()
            .any(|&node| element_of(new.plan.ty(node)).optional);
        let cardinality = cardinality_of(new.plan.ty(kept));
        let element = NqlType::new(element_kind(new.plan.ty(kept)).clone(), optional);
        let ty = wrap(element, &cardinality);
        kept = new.add_like(kind, ty, predicate);
    }
    let kind = NodeKind::Filter {
        input: matched,
        predicate: kept,
    };
    Some(new.add(kind, output_type.clone(), filter))
}

/// The bounds that the conjuncts `rest` put on one value of the target's rows
/// by values of the donor's: what the match need not give rows outside of. The
/// conjuncts stay, and are evaluated on the rows it gives.
fn within(new: &mut Rewrite, lifted: &Lifted, rest: &[NodeId]) -> Option<Within> {
    let mut found: Option<(NodeId, Vec<(Compared, NodeId)>)> = None;
    for &conjunct in rest {
        let NodeKind::Function {
            signature,
            arguments,
        } = new.plan.kind(conjunct)
        else {
            continue;
        };
        let Some(how) = Compared::of(&signature.function.name) else {
            continue;
        };
        let &[left, right] = arguments.as_slice() else {
            continue;
        };
        if !ordered_alike(&new.plan, left, right) {
            continue;
        }
        let sides = (
            side(&new.plan, lifted, left),
            side(&new.plan, lifted, right),
        );
        let (target, donor, how) = match sides {
            (Some(Side::Target), Some(Side::Donor)) => (left, right, how),
            (Some(Side::Donor), Some(Side::Target)) => (right, left, how.flipped()),
            _ => continue,
        };
        let target = unlift(new, lifted, target, Side::Target);
        let donor = unlift(new, lifted, donor, Side::Donor);
        match &mut found {
            None => found = Some((target, vec![(how, donor)])),
            Some((first, bounds)) => {
                if same_read(&new.plan, *first, target) {
                    bounds.push((how, donor));
                }
            }
        }
    }
    found.map(|(target, bounds)| Within { target, bounds })
}

/// Whether values of the two nodes are of one type whose keys order as they
/// compare.
fn ordered_alike(plan: &Plan, a: NodeId, b: NodeId) -> bool {
    let domain = |node: NodeId| {
        let primitive = element_kind(plan.ty(node)).as_primitive()?;
        match primitive.domain() {
            Domain::Integer { .. } => Some(0),
            Domain::Date => Some(1),
            Domain::Timestamp { .. } => Some(2),
            Domain::Text { .. } => Some(3),
            _ => None,
        }
    };
    domain(a).is_some() && domain(a) == domain(b)
}

/// Whether the two read the same field of the same value.
fn same_read(plan: &Plan, a: NodeId, b: NodeId) -> bool {
    if a == b {
        return true;
    }
    match (plan.kind(a), plan.kind(b)) {
        (
            NodeKind::FieldAccess {
                producer,
                field_name,
            },
            NodeKind::FieldAccess {
                producer: other,
                field_name: name,
            },
        ) => field_name == name && same_read(plan, *producer, *other),
        _ => false,
    }
}

/// The operands of the `and`s of `node`. Those of an operand that may be null
/// too, unlike what a reader is given (`split_and`): a row is kept only where
/// each is true, and what is left is evaluated on the matched rows alone.
fn all_conjuncts(plan: &Plan, node: NodeId, conjuncts: &mut Vec<NodeId>) {
    match plan.kind(node) {
        NodeKind::Function {
            signature,
            arguments,
        } if signature.function.name == "and" => {
            for &argument in arguments {
                all_conjuncts(plan, argument, conjuncts);
            }
        }
        _ => conjuncts.push(node),
    }
}

/// Whether `node` has one value per row filtered, or a list per such row.
fn is_row(plan: &Plan, lifted: &Lifted, node: NodeId) -> bool {
    let cardinality = cardinality_of(plan.ty(node));
    cardinality
        .get(lifted.depth)
        .is_some_and(|axis| same_alignment(&axis.alignment, &lifted.rows))
}

/// `conjunct` as an equality of a key of each side: `a = b`, or
/// `(a = b) ?? false`.
fn equality(new: &mut Rewrite, lifted: &Lifted, conjunct: NodeId) -> Option<Equality> {
    let mut test = conjunct;
    if let NodeKind::Coalesce { value, fallback } = *new.plan.kind(conjunct) {
        if literal(&new.plan, fallback) != Some(&Value::Bool(false)) {
            return None;
        }
        test = value;
    }
    let NodeKind::Function {
        signature,
        arguments,
    } = new.plan.kind(test)
    else {
        return None;
    };
    if signature.function.name != "=" {
        return None;
    }
    let &[left, right] = arguments.as_slice() else {
        return None;
    };
    let primitive = |node: NodeId| element_kind(new.plan.ty(node)).as_primitive();
    if !matchable(primitive(left)?, primitive(right)?) {
        return None;
    }
    let (target, donor) = match (
        side(&new.plan, lifted, left)?,
        side(&new.plan, lifted, right)?,
    ) {
        (Side::Target, Side::Donor) => (left, right),
        (Side::Donor, Side::Target) => (right, left),
        _ => return None,
    };
    Some(Equality {
        conjunct,
        target: unlift(new, lifted, target, Side::Target),
        donor: unlift(new, lifted, donor, Side::Donor),
    })
}

/// Whether values of these types are equal to `=` exactly where their match
/// keys are (`ValueKey::matching`), NaN aside.
fn matchable(a: &PrimitiveType, b: &PrimitiveType) -> bool {
    use Domain as D;
    match (a.domain(), b.domain()) {
        (D::Integer { .. } | D::Decimal { .. }, D::Integer { .. } | D::Decimal { .. }) => true,
        // A float beside a decimal is compared as floats, not by value.
        (D::Float { .. }, D::Float { .. }) => true,
        (D::Date | D::Timestamp { .. }, D::Date | D::Timestamp { .. }) => true,
        (D::Text { .. }, D::Text { .. } | D::OneOf(_)) => true,
        (D::OneOf(_), D::Text { .. }) => true,
        (D::OneOf(a), D::OneOf(b)) => a == b,
        (D::Bool, D::Bool) | (D::Bytes { .. }, D::Bytes { .. }) => true,
        (D::Opaque(a), D::Opaque(b)) => a == b,
        _ => false,
    }
}

/// The value of the literal `node` is, perhaps lifted.
fn literal(plan: &Plan, node: NodeId) -> Option<&Value> {
    match plan.kind(node) {
        NodeKind::Literal { value } => Some(value),
        NodeKind::Lift { producer, .. } => literal(plan, *producer),
        _ => None,
    }
}

pub(super) fn is_constant(plan: &Plan, node: NodeId) -> bool {
    match plan.kind(node) {
        NodeKind::Literal { .. } => true,
        NodeKind::Lift { producer, .. } => is_constant(plan, *producer),
        NodeKind::Cast { operand, .. } => is_constant(plan, *operand),
        NodeKind::Function { arguments, .. } => arguments.iter().all(|&a| is_constant(plan, a)),
        _ => false,
    }
}

/// The side the value of `node`, one per row filtered, is computed from; None
/// where it is of both, or not computed row by row.
fn side(plan: &Plan, lifted: &Lifted, node: NodeId) -> Option<Side> {
    if node == lifted.input {
        return Some(Side::Target);
    }
    if is_constant(plan, node) {
        return Some(Side::Constant);
    }
    if !is_row(plan, lifted, node) {
        return None;
    }
    match plan.kind(node) {
        NodeKind::Lift {
            producer,
            zip_depth,
            depth,
            ..
        } => {
            if lifted.dependent.contains(producer) {
                return None;
            }
            let cardinality = cardinality_of(plan.ty(*producer));
            // A value of the target's rows, lifted as they are.
            let target = cardinality_of(plan.ty(lifted.target));
            let own = lifted.zip_depth + 1;
            let of_target = (*zip_depth, *depth) == (lifted.zip_depth, lifted.depth)
                && cardinality.len() >= own
                && same_cardinality(&cardinality[..own], &target[..own]);
            if of_target {
                return Some(Side::Target);
            }
            // A value of an outer row, repeated for each row filtered.
            let of_donor = *depth == lifted.depth + 1 && *zip_depth <= lifted.depth;
            of_donor.then_some(Side::Donor)
        }
        NodeKind::FieldAccess { producer, .. } => side(plan, lifted, *producer),
        NodeKind::Cast { depth, .. } if *depth != lifted.depth + 1 => None,
        NodeKind::Function { .. }
        | NodeKind::Cast { .. }
        | NodeKind::Coalesce { .. }
        | NodeKind::HasValue { .. }
        | NodeKind::Aggregate { .. } => {
            let mut sides = Side::Constant;
            for slot in slots(plan.kind(node)) {
                match (sides, side(plan, lifted, slot.child)?) {
                    (_, Side::Constant) => {}
                    (Side::Constant, one) => sides = one,
                    (before, one) if before == one => {}
                    _ => return None,
                }
            }
            Some(sides)
        }
        _ => None,
    }
}

/// `node`, a value of one `side` for each row filtered, as a value for each of
/// that side's own rows.
fn unlift(new: &mut Rewrite, lifted: &Lifted, node: NodeId, side: Side) -> NodeId {
    if node == lifted.input {
        return lifted.target;
    }
    let (rows, depth) = match side {
        Side::Target => (lifted.target, lifted.zip_depth + 1),
        Side::Donor => (lifted.donor, lifted.depth),
        Side::Constant => unreachable!("a key is of a side"),
    };
    let constant = is_constant(&new.plan, node);
    if let NodeKind::Lift {
        producer,
        zip_depth,
        ..
    } = *new.plan.kind(node)
    {
        // A constant may be lifted more than once.
        if constant && list_depth(new.plan.ty(producer)) > 0 {
            return unlift(new, lifted, producer, side);
        }
        let zipped = match constant {
            true => 0,
            false => zip_depth,
        };
        if (!constant && side == Side::Target) || zipped == depth {
            return producer;
        }
        let mut cardinality = cardinality_of(new.plan.ty(rows));
        cardinality.truncate(depth);
        cardinality.extend(cardinality_of(new.plan.ty(producer)).split_off(zipped));
        let ty = wrap(element_of(new.plan.ty(producer)).clone(), &cardinality);
        let kind = NodeKind::Lift {
            producer,
            donor: rows,
            zip_depth: zipped,
            depth,
        };
        return new.add_like(kind, ty, node);
    }

    // What is computed, over its operands unlifted.
    let mut kind = new.plan.kind(node).clone();
    kind = map_children(&kind, &mut |child| unlift(new, lifted, child, side));
    if let NodeKind::Cast { depth: cast, .. } = &mut kind {
        *cast = depth;
    }
    // The side's rows, then what each of them has a list of.
    let mut cardinality = cardinality_of(new.plan.ty(rows));
    cardinality.truncate(depth);
    cardinality.extend(cardinality_of(new.plan.ty(node)).split_off(lifted.depth + 1));
    let ty = wrap(element_of(new.plan.ty(node)).clone(), &cardinality);
    new.add_like(kind, ty, node)
}

/// Whether `node`, part of what is left of the predicate, can be computed over
/// the matched rows.
fn rebuildable(plan: &Plan, lifted: &Lifted, node: NodeId) -> bool {
    if node == lifted.input || !is_row(plan, lifted, node) {
        return true;
    }
    if let Some(producer) = of_target(plan, lifted, node) {
        return lowerable(plan, lifted, producer);
    }
    let again = |child: NodeId| rebuildable(plan, lifted, child);
    // The child that gives `node` its rows must be rebuilt with it.
    let gives = |child: NodeId| is_row(plan, lifted, child) && again(child);
    match plan.kind(node) {
        // The donor gives only its lengths: the matched rows do.
        NodeKind::Lift {
            producer, depth, ..
        } if *depth == lifted.depth + 1 => again(*producer),
        NodeKind::Lift {
            producer,
            donor,
            depth,
            ..
        } => match *depth > lifted.depth {
            true => gives(*donor) && again(*producer),
            false => gives(*producer),
        },
        NodeKind::Match { donor, depth, .. } => {
            let children = slots(plan.kind(node));
            *depth > lifted.depth && gives(*donor) && children.iter().all(|s| again(s.child))
        }
        kind => {
            let children = slots(kind);
            children.iter().any(|s| is_row(plan, lifted, s.child))
                && children.iter().all(|s| again(s.child))
        }
    }
}

/// `node` over the matched rows, whose alignment is `alignment`: `rebuilt`
/// gives them for the filter's input, and holds what is rebuilt.
fn rebuild(
    new: &mut Rewrite,
    lifted: &Lifted,
    node: NodeId,
    alignment: &Alignment,
    rebuilt: &mut HashMap<NodeId, NodeId>,
) -> NodeId {
    if let Some(&done) = rebuilt.get(&node) {
        return done;
    }
    if !is_row(&new.plan, lifted, node) {
        return node;
    }
    if let Some(producer) = of_target(&new.plan, lifted, node) {
        let done = lower(new, lifted, producer, rebuilt[&lifted.input], rebuilt);
        rebuilt.insert(node, done);
        return done;
    }
    let mut kind = new.plan.kind(node).clone();
    match &mut kind {
        NodeKind::Lift {
            producer,
            donor,
            depth,
            ..
        } if *depth == lifted.depth + 1 => {
            *producer = rebuild(new, lifted, *producer, alignment, rebuilt);
            *donor = rebuilt[&lifted.input];
        }
        _ => {
            kind = map_children(&kind, &mut |child| {
                rebuild(new, lifted, child, alignment, rebuilt)
            });
        }
    }
    let mut cardinality = cardinality_of(new.plan.ty(node));
    cardinality[lifted.depth] = Axis::new(alignment.clone(), cardinality[lifted.depth].optional);
    let ty = wrap(element_of(new.plan.ty(node)).clone(), &cardinality);
    let done = new.add_like(kind, ty, node);
    rebuilt.insert(node, done);
    done
}

/// The value of the target's rows that `node` lifts as they are, where it
/// does.
fn of_target(plan: &Plan, lifted: &Lifted, node: NodeId) -> Option<NodeId> {
    let NodeKind::Lift {
        producer,
        zip_depth,
        depth,
        ..
    } = *plan.kind(node)
    else {
        return None;
    };
    if (zip_depth, depth) != (lifted.zip_depth, lifted.depth) {
        return None;
    }
    let own = lifted.zip_depth + 1;
    let target = cardinality_of(plan.ty(lifted.target));
    let cardinality = cardinality_of(plan.ty(producer));
    let rows = cardinality.len() >= own && same_cardinality(&cardinality[..own], &target[..own]);
    rows.then_some(producer)
}

/// Whether `node` is computed from the target's rows.
fn reads_target(plan: &Plan, lifted: &Lifted, node: NodeId) -> bool {
    post_order(plan, node).contains(&lifted.target)
}

/// Whether `node`, a value of the target's rows, can be computed over the
/// matched rows.
fn lowerable(plan: &Plan, lifted: &Lifted, node: NodeId) -> bool {
    if node == lifted.target || is_constant(plan, node) {
        return true;
    }
    let again = |child: NodeId| lowerable(plan, lifted, child);
    match plan.kind(node) {
        // A value from outside the rows is lifted over the matched ones.
        NodeKind::Lift {
            producer, donor, ..
        } => again(*donor) && (!reads_target(plan, lifted, *producer) || again(*producer)),
        NodeKind::FieldAccess { .. }
        | NodeKind::Function { .. }
        | NodeKind::Cast { .. }
        | NodeKind::Coalesce { .. }
        | NodeKind::HasValue { .. }
        | NodeKind::Struct { .. }
        | NodeKind::Projection { .. }
        | NodeKind::Filter { .. }
        | NodeKind::Flatten { .. }
        | NodeKind::Aggregate { .. } => slots(plan.kind(node)).iter().all(|s| again(s.child)),
        _ => false,
    }
}

/// `node`, a value of the target's rows, over the rows of `matched`.
fn lower(
    new: &mut Rewrite,
    lifted: &Lifted,
    node: NodeId,
    matched: NodeId,
    lowered: &mut HashMap<NodeId, NodeId>,
) -> NodeId {
    if node == lifted.target {
        return matched;
    }
    if let Some(&done) = lowered.get(&node) {
        return done;
    }
    // The matched rows are at the context's axes, then their own.
    let own = lifted.zip_depth + 1;
    let by = lifted.depth - lifted.zip_depth;
    let mut cardinality = cardinality_of(new.plan.ty(matched));
    cardinality.truncate(lifted.depth + 1);
    cardinality.extend(cardinality_of(new.plan.ty(node)).split_off(own));
    let ty = wrap(element_of(new.plan.ty(node)).clone(), &cardinality);

    // A constant is lifted over them.
    if is_constant(&new.plan, node) {
        let mut value = node;
        while let NodeKind::Lift { producer, .. } = *new.plan.kind(value) {
            value = producer;
        }
        if list_depth(new.plan.ty(value)) == 0 {
            let kind = NodeKind::Lift {
                producer: value,
                donor: matched,
                zip_depth: 0,
                depth: cardinality.len(),
            };
            let done = new.add_like(kind, ty, node);
            lowered.insert(node, done);
            return done;
        }
    }

    let mut kind = new.plan.kind(node).clone();
    match &mut kind {
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } => {
            // A value of the rows stays paired with them.
            if *zip_depth >= own && reads_target(&new.plan, lifted, *producer) {
                *producer = lower(new, lifted, *producer, matched, lowered);
                *zip_depth += by;
            }
            *donor = lower(new, lifted, *donor, matched, lowered);
            *depth += by;
        }
        _ => {
            kind = map_children(&kind, &mut |child| {
                lower(new, lifted, child, matched, lowered)
            });
            if let NodeKind::Cast { depth, .. } | NodeKind::Projection { depth, .. } = &mut kind {
                *depth += by;
            }
        }
    }
    let done = new.add_like(kind, ty, node);
    lowered.insert(node, done);
    done
}

/// Whether no error value arises in computing `node` from what is read.
fn cannot_fail(plan: &Plan, node: NodeId) -> bool {
    post_order(plan, node)
        .into_iter()
        .all(|id| match plan.kind(id) {
            NodeKind::Literal { .. }
            | NodeKind::Scan { .. }
            | NodeKind::Struct { .. }
            | NodeKind::Projection { .. }
            | NodeKind::ListLiteral { .. }
            | NodeKind::FieldAccess { .. }
            | NodeKind::Lift { .. }
            | NodeKind::Filter { .. }
            | NodeKind::Match { .. }
            | NodeKind::GroupBy { .. }
            | NodeKind::Flatten { .. }
            | NodeKind::Coalesce { .. }
            | NodeKind::HasValue { .. } => true,
            NodeKind::Function { signature, .. } => {
                ["=", "!=", "<", "<=", ">", ">=", "and", "or", "not"]
                    .contains(&signature.function.name.as_str())
            }
            NodeKind::Aggregate { signature, .. } => signature.declared_by.name() == "count",
            NodeKind::Cast {
                conversion,
                cast_if,
                ..
            } => *cast_if || conversion.as_ref().is_some_and(|c| c.implicit),
            _ => false,
        })
}

// --- Links ---------------------------------------------------------------------

/// Makes each read of a relational link that asks for nothing but fields a
/// `Match` of all the rows of its target on the link's fields. Links with one
/// reader share one `Target`.
pub fn links_as_matches(plan: &Plan, root: NodeId) -> Rewritten {
    let mut targets = Targets::default();
    rewrite(plan, root, |new, kind, output_type, id| {
        let NodeKind::Link {
            producer,
            link,
            request,
        } = kind
        else {
            return None;
        };
        if link.to.is_empty() || asks(request) {
            return None;
        }
        let (target, on) = targets.pairs(new, *producer, link, id);
        let rows = match link.ty.kind {
            Kind::List(_) => MatchRows::Linked(link.clone()),
            _ => MatchRows::First(link.clone()),
        };
        let kind = NodeKind::Match {
            target,
            donor: *producer,
            zip_depth: 0,
            depth: list_depth(new.plan.ty(*producer)),
            on,
            within: None,
            rows,
        };
        Some(new.add(kind, output_type.clone(), id))
    })
}

/// Whether a read asks for more than fields.
fn asks(request: &Request) -> bool {
    !request.filter.is_empty()
        || !request.order.is_empty()
        || !request.by.is_empty()
        || request.limit.is_some()
        || request.aggregate.is_some()
}

/// The targets of the links made matches, and the key fields read of rows.
#[derive(Default)]
struct Targets {
    targets: Vec<(Arc<LinkDef>, NodeId)>,
    fields: HashMap<(NodeId, String), NodeId>,
}

impl Targets {
    /// All the rows of the target of `link`, read once for the links of one
    /// reader, and the fields that pair them with `producer`'s, each side's.
    fn pairs(
        &mut self,
        new: &mut Rewrite,
        producer: NodeId,
        link: &Arc<LinkDef>,
        id: NodeId,
    ) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let record = struct_element(&link.ty);
        let shared = self.targets.iter().find(|(other, node)| {
            let element = element_kind(new.plan.ty(*node));
            Arc::ptr_eq(&other.reader, &link.reader)
                && same_kind_with(element, &Kind::Struct(record.clone()), false, true)
        });
        let target = match shared {
            Some(&(_, node)) => node,
            None => {
                let ty = NqlType::list(
                    Alignment::minted(Minted::Rows),
                    NqlType::new(record.clone(), false),
                    false,
                );
                let node = new.add(NodeKind::Target { link: link.clone() }, ty, id);
                self.targets.push((link.clone(), node));
                node
            }
        };

        let mut field = |new: &mut Rewrite, rows: NodeId, name: &str| {
            *self
                .fields
                .entry((rows, name.to_string()))
                .or_insert_with(|| {
                    let rows_type = new.plan.ty(rows);
                    let field = &struct_element(rows_type).get_field(name).ty;
                    let ty = effective_field_type(field, rows_type);
                    let kind = NodeKind::FieldAccess {
                        producer: rows,
                        field_name: name.to_string(),
                    };
                    new.add(kind, ty, id)
                })
        };
        let on = link
            .to
            .iter()
            .zip(&link.on)
            .map(|(to, on)| (field(new, target, to), field(new, producer, on)))
            .collect();
        (target, on)
    }
}
