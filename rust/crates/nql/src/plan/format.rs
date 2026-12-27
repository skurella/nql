//! The plan's text: types (`TypeFormatter`) and SSA-style nodes
//! (`format_lqp`).

use crate::syntax::names::quoted;
use std::collections::HashMap;
use std::sync::Arc;

use crate::package::{Reader, Request};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::dynamic::DynamicNode;
use crate::plan::lookup::LookupList;
use crate::plan::node::{MatchRows, NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::slots::slots;
use crate::types::cardinality::{Alignment, Axis};
use crate::types::element::Kind;
use crate::types::syntax::{cast_target_syntax, type_syntax};
use crate::types::ty::{cardinality_of, element_kind, element_of, strip, NqlType};
use crate::types::value::format_literal;
use crate::types::walk::{walk_type, Walker};

/// Writes types as text, naming alignments A, B, ... in first-seen order; an
/// alignment keeps its name for the life of the formatter.
#[derive(Default)]
pub struct TypeFormatter {
    alignment_names: HashMap<Alignment, String>,
}

impl TypeFormatter {
    pub fn new() -> TypeFormatter {
        TypeFormatter::default()
    }

    /// `element @ (A, B)`. An optional element is `element?`, and a list
    /// that may be null marks its axis's alignment: `int @ (A?,)` is an
    /// optional list, `int @ (A, B?)` a list of optional lists.
    pub fn format(&mut self, ty: &NqlType) -> String {
        walk_type(ty, &mut FormatWalker(self))
    }

    fn format_cardinality(&mut self, cardinality: &[Axis]) -> String {
        if cardinality.is_empty() {
            return String::new();
        }
        let names = self.alignment_names(cardinality);
        let parts: Vec<String> = names
            .iter()
            .zip(cardinality)
            .map(|(name, axis)| format!("{name}{}", if axis.optional { "?" } else { "" }))
            .collect();
        let parts = parts.join(", ");
        if cardinality.len() == 1 {
            format!(" @ ({parts},)")
        } else {
            format!(" @ ({parts})")
        }
    }

    /// Names for the cardinality's alignments, outermost first; an alignment
    /// keeps its name for the life of this formatter.
    pub fn alignment_names(&mut self, cardinality: &[Axis]) -> Vec<String> {
        cardinality
            .iter()
            .map(|axis| self.alignment_name(&axis.alignment))
            .collect()
    }

    fn alignment_name(&mut self, alignment: &Alignment) -> String {
        if let Some(name) = self.alignment_names.get(alignment) {
            return name.clone();
        }
        let mut n = self.alignment_names.len() + 1;
        let mut name = String::new();
        while n > 0 {
            let remainder = (n - 1) % 26;
            n = (n - 1) / 26;
            name.insert(0, char::from(b'A' + remainder as u8));
        }
        self.alignment_names.insert(alignment.clone(), name.clone());
        name
    }
}

struct FormatWalker<'a>(&'a mut TypeFormatter);

impl Walker<String> for FormatWalker<'_> {
    // Names the alignments outermost first, before the fields'.
    fn enter(&mut self, ty: &NqlType) {
        self.0.alignment_names(&cardinality_of(ty));
    }

    fn leave(&mut self, ty: &NqlType, fields: Vec<String>) -> String {
        let cardinality = self.0.format_cardinality(&cardinality_of(ty));
        let mut base = match element_kind(ty) {
            Kind::Struct(s) => {
                let entries: Vec<String> = s
                    .fields
                    .iter()
                    .zip(&fields)
                    .map(|(field, text)| format!("{}: {text}", quoted(&field.name)))
                    .collect();
                format!("{{{}}}", entries.join(", "))
            }
            Kind::Primitive(p) => p.qualified_name().to_string(),
            Kind::List(_) => unreachable!("an element is not a list"),
        };
        if element_of(ty).optional {
            base.push('?');
        }
        base + &cardinality
    }
}

/// What a read does, as its reader says it. Without a reader to say it,
/// nothing for a read of every row whole.
fn request_text(request: &Request, reader: Option<&Arc<dyn Reader>>, by: &[String]) -> String {
    if request.is_empty() && reader.is_none() {
        return String::new();
    }
    let mut request = request.clone();
    request.by = by.to_vec();
    match reader {
        Some(reader) => format!(" [{}]", reader.describe(&request)),
        None => " [pushed down]".to_string(),
    }
}

/// Serializes the plan below `root` to SSA-style text: one node per line,
/// post-order depth first, shared nodes emitted once and referenced by `%N`
/// elsewhere, where `N` is the node's position in the walk. Pass the
/// `type_formatter` to share its alignment names with other output.
pub fn format_lqp(plan: &Plan, root: NodeId, type_formatter: &mut TypeFormatter) -> String {
    format_lqp_in(plan, root, type_formatter, None)
}

/// `format_lqp`, with the sources of `catalog` to say what each read does.
pub fn format_lqp_in(
    plan: &Plan,
    root: NodeId,
    type_formatter: &mut TypeFormatter,
    catalog: Option<&SchemaCatalog>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut numbered: HashMap<NodeId, usize> = HashMap::new();
    // Each frame is a node and the children of its slots not yet visited.
    let mut stack: Vec<(NodeId, Vec<NodeId>, usize)> = Vec::new();
    if !numbered.contains_key(&root) {
        let children = slots(plan.kind(root))
            .into_iter()
            .map(|s| s.child)
            .collect();
        stack.push((root, children, 0));
    }
    while let Some((node, children, next)) = stack.last_mut() {
        if let Some(&child) = children.get(*next) {
            *next += 1;
            if !numbered.contains_key(&child) {
                let grandchildren = slots(plan.kind(child))
                    .into_iter()
                    .map(|s| s.child)
                    .collect();
                stack.push((child, grandchildren, 0));
            }
            continue;
        }
        let node = *node;
        stack.pop();
        let line = format_node(plan, node, &numbered, type_formatter, catalog);
        numbered.insert(node, lines.len());
        lines.push(format!("%{} = {line}", lines.len()));
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// A node's text after `%N = `, whose children are numbered.
fn format_node(
    plan: &Plan,
    id: NodeId,
    numbered: &HashMap<NodeId, usize>,
    type_formatter: &mut TypeFormatter,
    catalog: Option<&SchemaCatalog>,
) -> String {
    let r = |child: &NodeId| format!("%{}", numbered[child]);
    let node = plan.node(id);
    let list = |children: &[NodeId]| children.iter().map(&r).collect::<Vec<_>>().join(", ");
    let expr = match &node.kind {
        NodeKind::Literal { value } => format!("literal {}", format_literal(value)),
        NodeKind::Scan { key, request } => {
            let reader = catalog
                .and_then(|catalog| catalog.get_source(key))
                .map(|source| &source.reader);
            let text = request_text(request, reader, &[]);
            format!("scan \"{key}\"{text}")
        }
        NodeKind::Link {
            producer,
            link,
            request,
        } => format!(
            "link {} \"{}\"{}",
            r(producer),
            link.name,
            request_text(
                request,
                // Without a catalog, only what was pushed is said.
                (catalog.is_some() || !request.is_empty()).then_some(&link.reader),
                &link.to
            )
        ),
        NodeKind::Lookup(lookup) => {
            let source = match &lookup.list {
                LookupList::Node(node) => r(node),
                LookupList::Scan { key } => format!("scan \"{key}\""),
                LookupList::Link { producer, link } => {
                    format!("link {} \"{}\"", r(producer), link.name)
                }
            };
            let keys: Vec<String> = lookup
                .keys
                .iter()
                .map(|key| {
                    let path: String = key
                        .path
                        .iter()
                        .map(|(f, _)| format!(".{}", quoted(f)))
                        .collect();
                    format!("{} = {}{path}", quoted(&key.field), r(&key.value))
                })
                .collect();
            let reader = match &lookup.list {
                LookupList::Node(_) => None,
                LookupList::Scan { key } => catalog
                    .and_then(|catalog| catalog.get_source(key))
                    .map(|source| &source.reader),
                LookupList::Link { link, .. } => Some(&link.reader),
            };
            let read = match lookup.by_key {
                true => {
                    let by: Vec<String> = lookup.keys.iter().map(|k| k.field.clone()).collect();
                    let request = &lookup.request;
                    request_text(request, reader.filter(|_| catalog.is_some()), &by)
                }
                false => String::new(),
            };
            format!(
                "lookup {source} for {} by {}{read}",
                r(&lookup.rows),
                keys.join(", ")
            )
        }
        NodeKind::Struct { fields } => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(name, child)| format!("{}: {}", quoted(name), r(child)))
                .collect();
            format!("struct {{{}}}", fields.join(", "))
        }
        NodeKind::Projection {
            input,
            value,
            depth,
        } => format!("projection {} over {} depth {depth}", r(value), r(input)),
        NodeKind::ListLiteral { elements, depth } => {
            format!("list_literal [{}] depth {depth}", list(elements))
        }
        NodeKind::FieldAccess {
            producer,
            field_name,
        } => format!("field_access {} \"{field_name}\"", r(producer)),
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } => format!(
            "lift {} to {} zip_depth {zip_depth} depth {depth}",
            r(producer),
            r(donor)
        ),
        NodeKind::Filter { input, predicate } => {
            format!("filter {} by {}", r(input), r(predicate))
        }
        NodeKind::Match {
            target,
            donor,
            zip_depth,
            depth,
            on,
            within,
            rows,
        } => {
            let on: Vec<String> = on
                .iter()
                .map(|(target, donor)| format!("{} = {}", r(target), r(donor)))
                .collect();
            let mut text = format!(
                "match {} to {} on {} zip_depth {zip_depth} depth {depth}",
                r(target),
                r(donor),
                on.join(" and ")
            );
            if let Some(within) = within {
                let bounds: Vec<String> = within
                    .bounds
                    .iter()
                    .map(|(how, bound)| {
                        format!("{} {} {}", r(&within.target), how.sign(), r(bound))
                    })
                    .collect();
                text += &format!(" within {}", bounds.join(" and "));
            }
            match rows {
                MatchRows::All => {}
                MatchRows::Linked(link) => text += &format!(" link \"{}\"", link.name),
                MatchRows::First(link) => text += &format!(" first \"{}\"", link.name),
            }
            text
        }
        NodeKind::Target { link } => format!("target \"{}\"", link.name),
        NodeKind::GroupBy { input, key } => format!("group {} by {}", r(input), r(key)),
        NodeKind::Flatten { input } => format!("flatten {}", r(input)),
        NodeKind::Function {
            signature,
            arguments,
        } => format!("function {} ({})", signature.function.name, list(arguments)),
        NodeKind::Aggregate { signature, operand } => {
            format!("aggregate {} {}", signature.declared_by.name(), r(operand))
        }
        NodeKind::Cast {
            operand,
            cast_if,
            depth,
            ..
        } => {
            let keyword = if *cast_if { "cast?" } else { "cast" };
            let target = type_syntax(strip(&node.output_type, *depth));
            format!("{keyword} {} to {target}", r(operand))
        }
        NodeKind::Coalesce { value, fallback } => {
            format!("coalesce {} {}", r(value), r(fallback))
        }
        NodeKind::HasValue { operand } => format!("has_value {}", r(operand)),
        NodeKind::Dynamic(dynamic) => {
            let name = dynamic.name();
            match dynamic {
                DynamicNode::Field {
                    producer,
                    field_name,
                } => format!("{name} {} \"{field_name}\"", r(producer)),
                DynamicNode::Collect { input, value } => {
                    format!("{name} {} of {}", r(value), r(input))
                }
                DynamicNode::Cast { operand, depth, .. } => {
                    let target = cast_target_syntax(strip(&node.output_type, *depth));
                    format!("{name} {} to {target}", r(operand))
                }
                DynamicNode::Elements { input } => format!("{name} {}", r(input)),
                DynamicNode::Entries { operand } | DynamicNode::KindOf { operand } => {
                    format!("{name} {}", r(operand))
                }
            }
        }
        NodeKind::StructType {
            names, arguments, ..
        } => {
            let fields: Vec<String> = names
                .iter()
                .zip(arguments)
                .map(|(name, child)| format!("{}: {}", quoted(name), r(child)))
                .collect();
            format!("struct_type ({})", fields.join(", "))
        }
        NodeKind::Apply {
            operation,
            arguments,
            ..
        } => match (operation, arguments.as_slice()) {
            (Operation::Sort { .. }, [input, key]) => format!("sort {} by {}", r(input), r(key)),
            (Operation::Direct { .. }, [operand]) => {
                format!("{} {}", operation.name(), r(operand))
            }
            _ => format!("{} ({})", operation.name(), list(arguments)),
        },
        NodeKind::Placeholder => "placeholder".to_string(),
        NodeKind::Recurse {
            start,
            step,
            key,
            max_depth,
            ..
        } => {
            let mut text = format!("recurse {} step {}", r(start), r(step));
            if let Some(key) = key {
                text += &format!(" distinct {}", r(key));
            }
            if let Some(max_depth) = max_depth {
                text += &format!(" max_depth {}", r(max_depth));
            }
            text
        }
    };
    format!("{expr} : {}", type_formatter.format(&node.output_type))
}
