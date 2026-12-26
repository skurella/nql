//! `sort`, `desc`, `asc`, `distinct`, `union` and `union_all`: list
//! functions that rearrange the elements of a list, per row of the enclosing
//! context `K`.

use std::sync::Arc;

use crate::error::{singleton_message, ErrorKind, NqlError};
use crate::plan::derive::unified;
use crate::plan::direction::descending;
use crate::plan::functions::{is_opaque, no_order, Call, Doc, Function, Parameter, PassedBy};
use crate::plan::node::{NodeId, NodeKind};
use crate::plan::ops::{Operation, Order, SortKey, SortKeys};
use crate::syntax::span::Span;
use crate::types::cardinality::{Alignment, Axis, Cardinality, Minted};
use crate::types::element::{Kind, PrimitiveType};
use crate::types::ty::{
    cardinality_of, common_type, element_of, list_depth, relative_field_type, same_type_with,
    strip, struct_element, wrap, NqlType,
};

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// How values of `ty` compare, or None where they are not orderable: lists,
/// types, `dynamic` values, and structs with such a field.
pub fn order_of(ty: &NqlType) -> Option<Order> {
    match &ty.kind {
        Kind::List(_) => None,
        Kind::Struct(s) => s
            .fields
            .iter()
            .map(|field| order_of(&field.ty))
            .collect::<Option<Vec<Order>>>()
            .map(Order::Fields),
        Kind::Primitive(p) => Order::of(p.domain()),
    }
}

/// What a key of type `ty`, which `order_of` gives no order, says: that the
/// values of an opaque type in it have none, or else `otherwise`.
fn unordered(ty: &NqlType, otherwise: &str) -> String {
    fn opaque(ty: &NqlType) -> Option<&PrimitiveType> {
        match &ty.kind {
            Kind::List(_) => None,
            Kind::Struct(s) => s.fields.iter().find_map(|field| opaque(&field.ty)),
            Kind::Primitive(p) => is_opaque(p).then_some(p),
        }
    }
    opaque(ty).map_or_else(|| otherwise.to_string(), no_order)
}

/// The list `name` is applied to: the node of its argument `parameter`, which
/// must be a list in each row of the context.
fn list_argument(
    call: &mut dyn Call,
    name: &str,
    parameter: &str,
) -> Result<(NodeId, Cardinality), NqlError> {
    let node = call.argument(parameter)?.node;
    let context = call.context();
    if list_depth(call.plan().ty(node)) <= context.len() {
        return Err(annotation_error(
            singleton_message(name, &context, call.sibling_named(parameter)),
            call.span(),
        ));
    }
    Ok((node, context))
}

/// `ty` with the list past `context` given a fresh alignment: its rows are
/// rearranged.
fn rearranged(ty: &NqlType, context: &[Axis]) -> NqlType {
    let mut cardinality = cardinality_of(ty);
    let depth = context.len();
    cardinality[depth] = Axis::new(Alignment::minted(Minted::Rows), cardinality[depth].optional);
    wrap(element_of(ty).clone(), &cardinality)
}

/// `sort(x, by: e)`, or `by: {…}` for several keys.
pub struct SortFunction {
    parameters: Vec<Parameter>,
}

impl SortFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> SortFunction {
        SortFunction {
            parameters: vec![
                Parameter::positional("input", None),
                Parameter {
                    name: "by",
                    ty: None,
                    passed_by: PassedBy::Name,
                    default: None,
                    example: Some("amount"),
                },
            ],
        }
    }
}

impl Function for SortFunction {
    fn name(&self) -> &str {
        "sort"
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The elements of the list in order, by the fields of `by:` or else by \
                      themselves; stable, nulls last.",
            example: "sort([3, 1, 2])",
        })
    }

    /// Reorders the immediate elements of `x` once per row of `K`. `by:` is
    /// evaluated once per immediate element: a value is the key, and of a
    /// struct literal each field compares; each in the direction of its list.
    /// Without `by:` the element is the key, in the direction of `x`.
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let (input, context) = list_argument(call, "sort", "input")?;
        let depth = context.len();
        let input_type = call.plan().ty(input).clone();
        let not_orderable =
            |ty: &NqlType, span| annotation_error(unordered(ty, "sort key is not orderable"), span);
        let (keys, key_node) = if call.uses_default_argument("by") {
            let element = strip(&input_type, depth + 1);
            let order = order_of(element).ok_or_else(|| not_orderable(element, call.span()))?;
            let key = SortKey {
                order,
                descending: descending(call.plan(), input, depth),
            };
            (SortKeys::Element(key), input)
        } else if !call.argument_is_struct("by") {
            // One value per element is the key, `by: desc(price)`.
            let key_node = call.apply_expression("by", input)?;
            let ty = call.plan().ty(key_node).clone();
            let element = strip(&ty, depth + 1);
            let order = order_of(element).ok_or_else(|| not_orderable(element, call.span()))?;
            let key = SortKey {
                order,
                descending: descending(call.plan(), key_node, depth),
            };
            (SortKeys::Element(key), key_node)
        } else {
            let key_node = call.apply_argument("by", input, None)?;
            let key_struct = struct_element(call.plan().ty(key_node)).clone();
            let fields = match call.plan().kind(key_node) {
                NodeKind::Struct { fields } => fields.clone(),
                // `by: {}`, the struct `{}` lifted to the elements.
                _ => Vec::new(),
            };
            let mut keys = Vec::new();
            for (field, (name, node)) in key_struct.fields.iter().zip(&fields) {
                let order = order_of(&field.ty)
                    .ok_or_else(|| not_orderable(&field.ty, call.function_span("by", name)))?;
                keys.push(SortKey {
                    order,
                    descending: descending(call.plan(), *node, depth),
                });
            }
            (SortKeys::Fields(keys), key_node)
        };
        let output_type = rearranged(&input_type, &context);
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Sort { keys },
                arguments: vec![input, key_node],
                depth,
            },
            output_type,
        ))
    }
}

/// `desc(xs)` and `asc(xs)`: the list marked with a direction, which `sort`
/// reads.
pub struct DirectionFunction {
    descending: bool,
    parameters: Vec<Parameter>,
}

impl DirectionFunction {
    pub fn new(descending: bool) -> DirectionFunction {
        DirectionFunction {
            descending,
            parameters: vec![Parameter::positional("operand", None)],
        }
    }
}

impl Function for DirectionFunction {
    fn name(&self) -> &str {
        if self.descending {
            "desc"
        } else {
            "asc"
        }
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(if self.descending {
            Doc {
                summary: "The list, marked for `sort` to order descending.",
                example: "sort(desc([3, 1, 2]))",
            }
        } else {
            Doc {
                summary: "The list, marked for `sort` to order ascending, as lists are.",
                example: "sort(asc([3, 1, 2]))",
            }
        })
    }

    /// The operand is a list of values that are not lists: a list past `K`,
    /// or, one value per row inside a projection, the list of those rows.
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let operand = call.argument("operand")?.node;
        let operand_type = call.plan().ty(operand).clone();
        let depth = list_depth(&operand_type);
        let context = call.context().len();
        let name = self.name();
        if depth == 0 {
            return Err(annotation_error(
                format!("'{name}' needs a list"),
                call.span(),
            ));
        }
        if depth > context + 1 {
            return Err(annotation_error(
                format!("'{name}' takes a list of values, but each element here is a list"),
                call.span(),
            ));
        }
        if order_of(element_of(&operand_type)).is_none() {
            let otherwise = format!("'{name}' takes a list of orderable values");
            return Err(annotation_error(
                unordered(element_of(&operand_type), &otherwise),
                call.span(),
            ));
        }
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Direct {
                    descending: self.descending,
                },
                arguments: vec![operand],
                depth: 0,
            },
            operand_type,
        ))
    }
}

/// `distinct(xs)`.
pub struct DistinctFunction {
    parameters: Vec<Parameter>,
}

impl DistinctFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> DistinctFunction {
        DistinctFunction {
            parameters: vec![Parameter::positional("input", None)],
        }
    }
}

impl Function for DistinctFunction {
    fn name(&self) -> &str {
        "distinct"
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "Each element of the list once, in the order first seen.",
            example: "distinct([2, 1, 2])",
        })
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let (input, context) = list_argument(call, "distinct", "input")?;
        let output_type = rearranged(call.plan().ty(input), &context);
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Distinct,
                arguments: vec![input],
                depth: context.len(),
            },
            output_type,
        ))
    }
}

/// `union(a, b)`: the elements of both lists, each once; `union_all` keeps
/// them all.
pub struct UnionFunction {
    all: bool,
    parameters: Vec<Parameter>,
}

impl UnionFunction {
    pub fn new(all: bool) -> UnionFunction {
        UnionFunction {
            all,
            parameters: vec![
                Parameter::positional("a", None),
                Parameter::positional("b", None),
            ],
        }
    }
}

impl Function for UnionFunction {
    fn name(&self) -> &str {
        if self.all {
            "union_all"
        } else {
            "union"
        }
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(if self.all {
            Doc {
                summary: "The elements of the first list, then those of the second.",
                example: "union_all([1, 2], [2, 3])",
            }
        } else {
            Doc {
                summary: "The elements of both lists, each once.",
                example: "union([1, 2], [2, 3])",
            }
        })
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let name = if self.all { "union_all" } else { "union" };
        let (a, context) = list_argument(call, name, "a")?;
        let (b, _) = list_argument(call, name, "b")?;
        let types = [a, b].map(|node| relative_field_type(call.plan().ty(node), &context));
        // Both lists at their one common type.
        let (mut a, mut b) = (a, b);
        if let Some(common) = unified(&types, Minted::Rows) {
            for (node, ty) in [&mut a, &mut b].into_iter().zip(&types) {
                if !same_type_with(ty, &common, false, false) {
                    *node = call.coerce(*node, &common, call.span());
                }
            }
        }
        let types = [a, b].map(|node| relative_field_type(call.plan().ty(node), &context));
        let Some(common) = common_type(&types, Minted::Rows) else {
            return Err(annotation_error(
                format!("'{name}' takes two lists of the same type"),
                call.span(),
            ));
        };
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Union { all: self.all },
                arguments: vec![a, b],
                depth: context.len(),
            },
            wrap(common, &context),
        ))
    }
}
