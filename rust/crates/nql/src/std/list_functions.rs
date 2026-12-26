//! `group`, `flatten` and `has_value`: the list functions of
//! `functions/declarations.py` that are not aggregates.

use std::sync::Arc;

use crate::error::{singleton_message, ErrorKind, NqlError};
use crate::plan::functions::{Call, Default, Doc, Function, Parameter};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;
use crate::types::cardinality::{Alignment, Axis, Minted};
use crate::types::element::{FieldDef, PrimitiveType, StructType};
use crate::types::ty::{
    cardinality_of, effective_field_type, element_kind, element_of, is_optional_at, list_depth,
    outermost_optional_depth, struct_element, wrap, NqlType,
};

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

fn unsupported_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Unsupported, message, span)
}

/// `node`, or the value a projection step `node` gives, through every
/// projection: `x.(it)` gives `x`'s values.
fn projected_value(plan: &Plan, mut node: NodeId) -> NodeId {
    while let NodeKind::Projection { value, .. } = plan.kind(node) {
        node = *value;
    }
    node
}

/// Partitions the immediate elements of its input by a key, `group`.
pub struct GroupFunction {
    parameters: Vec<Parameter>,
}

impl GroupFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> GroupFunction {
        GroupFunction {
            parameters: vec![
                Parameter::positional("input", None),
                Parameter::named("by", Default::AllFields, "{status}"),
                Parameter::named("into", Default::ItAsValue, "{n: count(it)}"),
            ],
        }
    }
}

impl Function for GroupFunction {
    fn name(&self) -> &str {
        "group"
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The rows gathered by the fields of `by:`, with what `into:` makes of each group.",
            example: "group([{c: \"a\", n: 1}, {c: \"b\", n: 2}, {c: \"a\", n: 3}], by: {c}, into: {total: sum(n)})",
        })
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    /// `group(x, by: {k1, k2})`. The `by:` struct is the key: it is
    /// evaluated per element of `x` like the struct of `x.{...}`, and
    /// elements with equal keys form a group. Each output row is the key's
    /// fields spliced next to `value`. Without `by:` the key is the whole
    /// element, as with `by: {*}`: `group` finds distinct elements and
    /// `value` holds each one's occurrences.
    ///
    /// `group` groups the immediate elements of `x`, once per row of the
    /// enclosing context K, so `x` has exactly one axis past K. At top level
    /// `group(courses.lectures, by: {week})` is an error, since each element
    /// is one course's list of lectures: `group(flatten(courses.lectures),
    /// by: {week})` groups all lectures by week, and inside `courses.{...}`,
    /// `group(lectures, by: {week})` groups each course's.
    ///
    /// `value` rows are the elements without the fields the key carries: an
    /// element field is dropped when `by:` has a field of that name
    /// (docs/language/group.md).
    ///
    /// `into: {...}` builds each group's fields in place of `value`: it is
    /// evaluated once per group, with the key fields in scope and kept
    /// before its own, `it` the group's elements, and the elements' fields
    /// in scope as lists (docs/language/group.md).
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let input_lqp = call.argument("input")?.node;
        let input_type = call.plan().ty(input_lqp).clone();
        let Some(input_struct) = element_kind(&input_type).as_struct() else {
            return Err(annotation_error("group requires a struct", call.span()));
        };
        let context = call.context();
        if list_depth(&input_type) <= context.len() {
            return Err(annotation_error(
                singleton_message("group", &context, call.sibling_named("input")),
                call.span(),
            ));
        }
        if list_depth(&input_type) > context.len() + 1 {
            return Err(annotation_error(
                "group takes struct elements, but each element here is a list; \
                 flatten first: group(flatten(...), ...)",
                call.span(),
            ));
        }
        if element_of(&input_type).optional {
            return Err(unsupported_error(
                "group of a list with optional elements is not supported yet",
                call.span(),
            ));
        }
        // Of an optional list, the groups are null where the list is.
        let optional_list = is_optional_at(&input_type, context.len());

        // Evaluate the key per element.
        let key_lqp = call.apply_argument("by", input_lqp, None)?;
        let key_type = call.plan().ty(key_lqp).clone();
        let key_struct = struct_element(&key_type);

        // A key cannot be named `value`, whether written out or expanded by `*`.
        if key_struct.has_field("value") {
            return Err(annotation_error(
                "group key 'value' conflicts with group value field",
                call.function_span("by", "value"),
            ));
        }

        // A key named like an element field must be that field, because the
        // field is dropped from `value` rows. This is not a limit of the
        // language: such a key could be computed fine. It guards against a
        // key that silently replaces the element field the user meant to
        // keep. The key's plan decides, however it is spelled: `grade`,
        // `it.grade`, `it.(grade)`, or a sibling that reads it.
        let key_fields = match call.plan().kind(key_lqp) {
            NodeKind::Struct { fields } => fields.clone(),
            // `by: {}`, the struct `{}` lifted to the elements.
            NodeKind::Lift { producer, .. } if matches!(call.plan().kind(*producer), NodeKind::Struct { fields } if fields.is_empty()) => {
                Vec::new()
            }
            other => panic!("a group key that is not a struct: {other:?}"),
        };
        for (name, key_field) in &key_fields {
            let plan = call.plan();
            let is_element_field = match plan.kind(projected_value(plan, *key_field)) {
                NodeKind::FieldAccess {
                    producer,
                    field_name,
                } if field_name == name => {
                    projected_value(plan, *producer) == projected_value(plan, input_lqp)
                }
                NodeKind::Link { producer, link, .. } if link.name == *name => {
                    projected_value(plan, *producer) == projected_value(plan, input_lqp)
                }
                _ => false,
            };
            if input_struct.has_field(name) && !is_element_field {
                return Err(annotation_error(
                    format!(
                        "group key {} is not a pure field reference; give the key \
                         another name, e.g. {{k: ...}}",
                        py_repr_str(name)
                    ),
                    call.function_span("by", name),
                ));
            }
        }

        // The group node keeps the key whole, next to `value`, whose rows
        // drop the fields the key carries.
        let kept = input_struct
            .fields
            .iter()
            .filter(|f| !key_struct.has_field(&f.name))
            .cloned()
            .collect();
        let value_type = NqlType::list(
            Alignment::minted(Minted::Value),
            NqlType::new(input_struct.with_fields(kept), false),
            false,
        );
        // The groups partition the input's elements, once per row of the
        // context.
        let mut output_cardinality = context.clone();
        output_cardinality.push(Axis::new(Alignment::minted(Minted::Groups), optional_list));
        let key_whole_type = NqlType::new(key_struct.clone(), false);
        let group_struct = NqlType::structure(
            vec![
                FieldDef::new("key", key_whole_type.clone()),
                FieldDef::new("value", value_type.clone()),
            ],
            false,
        );
        let group_lqp = call.add(
            NodeKind::GroupBy {
                input: input_lqp,
                key: key_lqp,
            },
            wrap(group_struct, &output_cardinality),
        );
        let group_type = call.plan().ty(group_lqp).clone();
        let group_key_type = effective_field_type(&key_whole_type, &group_type);
        let group_key_lqp = call.add(
            NodeKind::FieldAccess {
                producer: group_lqp,
                field_name: "key".to_string(),
            },
            group_key_type.clone(),
        );
        // No query text produced the group node or its `key` read: they span
        // the call.
        call.set_span(group_lqp, call.span());
        call.set_span(group_key_lqp, call.span());
        let group_value_lqp = call.add(
            NodeKind::FieldAccess {
                producer: group_lqp,
                field_name: "value".to_string(),
            },
            effective_field_type(&value_type, &group_type),
        );

        // Each output row is the key's fields, then `into:`'s.
        let mut key_field_lqps: Vec<(String, NodeId)> = Vec::new();
        for key_field in &key_struct.fields {
            let access = call.add(
                NodeKind::FieldAccess {
                    producer: group_key_lqp,
                    field_name: key_field.name.clone(),
                },
                effective_field_type(&key_field.ty, &group_key_type),
            );
            key_field_lqps.push((key_field.name.clone(), access));
        }
        for (key_name, key_access) in &key_field_lqps {
            let span = call.function_span("by", key_name);
            call.set_span(*key_access, span);
        }

        // A left-out `into:` is `{value: it}`: the group's elements.
        let (into_fields, into_field_lqps): (Vec<FieldDef>, Vec<(String, NodeId)>) =
            if call.uses_default_argument("into") {
                // No query text produced the `value` read either.
                call.set_span(group_value_lqp, call.span());
                (
                    vec![FieldDef::new("value", value_type.clone())],
                    vec![("value".to_string(), group_value_lqp)],
                )
            } else {
                // `into:` is applied to the key, once per group: the key's
                // fields are in scope, `it` is the group's elements, and
                // their fields are lists.
                let into_lqp = call.apply_argument("into", group_key_lqp, Some(group_value_lqp))?;
                let into_type = call.plan().ty(into_lqp).clone();
                let into_struct = struct_element(&into_type);
                let mut into_field_lqps: Vec<(String, NodeId)> = Vec::new();
                for into_field in &into_struct.fields {
                    let access = call.add(
                        NodeKind::FieldAccess {
                            producer: into_lqp,
                            field_name: into_field.name.clone(),
                        },
                        effective_field_type(&into_field.ty, &into_type),
                    );
                    into_field_lqps.push((into_field.name.clone(), access));
                }
                for (into_name, into_access) in &into_field_lqps {
                    // The key's fields come first in the output row: `into:`
                    // cannot write them again.
                    if key_struct.has_field(into_name) {
                        return Err(annotation_error(
                            format!("duplicate field {}", py_repr_str(into_name)),
                            call.function_span("into", into_name),
                        )
                        .with_also(Some(call.function_span("by", into_name))));
                    }
                    let span = call.function_span("into", into_name);
                    call.set_span(*into_access, span);
                }
                (into_struct.fields.clone(), into_field_lqps)
            };

        // One struct per group; without fields, the struct `{}` lifted to the
        // groups.
        let mut struct_fields = key_struct.fields.clone();
        struct_fields.extend(into_fields);
        let output_struct = NqlType::structure(struct_fields, false);
        let output_type = wrap(output_struct, &output_cardinality);
        let mut output_fields = key_field_lqps;
        output_fields.extend(into_field_lqps);
        if output_fields.is_empty() {
            let empty = call.add(
                NodeKind::Struct {
                    fields: output_fields,
                },
                NqlType::new(StructType::new(Vec::new()), false),
            );
            call.set_span(empty, call.span());
            return Ok(call.add(
                NodeKind::Lift {
                    producer: empty,
                    donor: group_lqp,
                    zip_depth: 0,
                    depth: output_cardinality.len(),
                },
                output_type,
            ));
        }
        Ok(call.add(
            NodeKind::Struct {
                fields: output_fields,
            },
            output_type,
        ))
    }
}

/// Concatenates every axis of its input past K into one list, `flatten`.
pub struct FlattenFunction {
    parameters: Vec<Parameter>,
}

impl FlattenFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> FlattenFunction {
        FlattenFunction {
            parameters: vec![Parameter::positional("input", None)],
        }
    }
}

impl Function for FlattenFunction {
    fn name(&self) -> &str {
        "flatten"
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The elements of a list of lists, as one list.",
            example: "flatten([[1, 2], [3]])",
        })
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    /// `flatten(x)` concatenates every axis of `x` past the enclosing context
    /// K into one list, with a fresh alignment, once per row of K. `x` needs
    /// at least two axes past K: with one it is already a list per row of K,
    /// and there is nothing to flatten.
    ///
    /// - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` -> `(F,)`
    /// - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` -> `(D, F)`
    /// - error: `flatten(students)`, one axis past K
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let input_lqp = call.argument("input")?.node;
        let input_type = call.plan().ty(input_lqp).clone();
        let mut cardinality = call.context();
        if list_depth(&input_type) < cardinality.len() + 2 {
            return Err(annotation_error(
                "flatten input has nothing to flatten beneath the enclosing context; \
                 it needs a nested list",
                call.span(),
            ));
        }
        // Of an optional list, the result is null where the list is; a null
        // inner list adds no elements.
        let optional_list = is_optional_at(&input_type, cardinality.len());
        // Concatenating keeps the elements as they are.
        cardinality.push(Axis::new(Alignment::minted(Minted::Rows), optional_list));
        Ok(call.add(
            NodeKind::Flatten { input: input_lqp },
            wrap(element_of(&input_type).clone(), &cardinality),
        ))
    }
}

/// `has_value(x)`: whether `x` is present.
pub struct HasValueFunction {
    parameters: Vec<Parameter>,
}

impl HasValueFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> HasValueFunction {
        HasValueFunction {
            parameters: vec![Parameter::positional("operand", None)],
        }
    }
}

impl Function for HasValueFunction {
    fn name(&self) -> &str {
        "has_value"
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "Whether an optional value is there.",
            example: "has_value(1::int?)",
        })
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    /// `has_value(x)` tests the outermost `?` of `x` going inward from the
    /// enclosing context K: once per row of K where `x` is optional there, or
    /// on a list that is not optional, once per value at its first optional
    /// level. For `ys: list(int)?`, `has_value(ys)` is one bool; for
    /// `marks: list(int?)`, one bool per mark.
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let operand = call.argument("operand")?.node;
        let depth = call.context().len();
        let Some(resolved_depth) = outermost_optional_depth(call.plan().ty(operand), depth) else {
            return Err(annotation_error(
                "has_value needs an optional value",
                call.span(),
            ));
        };
        let mut cardinality = cardinality_of(call.plan().ty(operand));
        cardinality.truncate(resolved_depth);
        let element = NqlType::new(PrimitiveType::bool(), false);
        Ok(call.add(NodeKind::HasValue { operand }, wrap(element, &cardinality)))
    }
}
