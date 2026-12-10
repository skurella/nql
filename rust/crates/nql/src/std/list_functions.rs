//! `group`, `flatten` and `has_value`: the list functions of
//! `functions/declarations.py` that are not aggregates.

use crate::error::{singleton_message, ErrorKind, NqlError};
use crate::plan::functions::{Call, Default, ListFunction, NamedParameter, Parameter};
use crate::plan::node::{NodeId, NodeKind};
use crate::syntax::span::Span;
use crate::types::cardinality::{Alignment, Axis, Minted};
use crate::types::element::{Element, FieldDef, StructType};
use crate::types::ty::{
    effective_field_type, is_optional_at, is_optional_from, struct_element, NqlType,
};

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

fn unsupported_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Unsupported, message, span)
}

static GROUP_POSITIONAL: [Parameter; 1] = [Parameter::value("input")];
static GROUP_NAMED: [NamedParameter; 2] = [
    NamedParameter {
        parameter: Parameter::function("by", "{status}"),
        default: Default::AllFields,
    },
    NamedParameter {
        parameter: Parameter::function("into", "{n: count(it)}"),
        default: Default::ItAsValue,
    },
];

/// Partitions the immediate elements of its input by a key, `group`.
pub struct GroupFunction;

impl ListFunction for GroupFunction {
    fn name(&self) -> &str {
        "group"
    }

    fn positional_parameters(&self) -> &[Parameter] {
        &GROUP_POSITIONAL
    }

    fn named_parameters(&self) -> &[NamedParameter] {
        &GROUP_NAMED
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
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let input_lqp = call.argument("input")?.node;
        let input_type = call.plan().ty(input_lqp).clone();
        let Element::Struct(input_struct) = &input_type.element else {
            return Err(annotation_error("group requires a struct", call.span()));
        };
        let input_cardinality = &input_type.cardinality;
        let context = call.context();
        if input_cardinality.len() <= context.len() {
            return Err(annotation_error(
                singleton_message("group", &context),
                call.span(),
            ));
        }
        if input_cardinality.len() > context.len() + 1 {
            return Err(annotation_error(
                "group takes struct elements, but each element here is a list; \
                 flatten first: group(flatten(...), ...)",
                call.span(),
            ));
        }
        if is_optional_from(&input_type, context.len()) {
            return Err(unsupported_error(
                "group of an optional list or optional elements is not supported yet",
                call.span(),
            ));
        }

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
        // `it.grade`, or a sibling that reads it.
        let key_fields = match call.plan().kind(key_lqp) {
            NodeKind::Projection { fields, .. } => fields.clone(),
            other => panic!("the key is a projection, not {other:?}"),
        };
        for (name, key_field) in &key_fields {
            let is_element_field = match call.plan().kind(*key_field) {
                NodeKind::FieldAccess {
                    producer,
                    field_name,
                } => *producer == input_lqp && field_name == name,
                _ => false,
            };
            if input_struct.has_field(name) && !is_element_field {
                return Err(annotation_error(
                    format!(
                        "group key {} is not a pure field reference; give the key \
                         another name, e.g. {{k: ...}}",
                        crate::syntax::pychar::py_repr_str(name)
                    ),
                    call.function_span("by", name),
                ));
            }
        }

        // The group node keeps the key whole, next to `value`, whose rows
        // drop the fields the key carries.
        let value_type = NqlType::new(
            Element::Struct(StructType::new(
                input_struct
                    .fields
                    .iter()
                    .filter(|f| !key_struct.has_field(&f.name))
                    .cloned()
                    .collect(),
            )),
            vec![Axis::new(Alignment::minted(Minted::Value), false)],
            false,
        );
        // The groups partition the input's elements, once per row of the
        // context.
        let mut output_cardinality = context.clone();
        output_cardinality.push(Axis::new(Alignment::minted(Minted::Groups), false));
        let key_whole_type = NqlType::new(Element::Struct(key_struct.clone()), Vec::new(), false);
        let group_struct = StructType::new(vec![
            FieldDef::new("key", key_whole_type.clone()),
            FieldDef::new("value", value_type.clone()),
        ]);
        let group_lqp = call.add(
            NodeKind::GroupBy {
                input: input_lqp,
                key: key_lqp,
            },
            NqlType::new(
                Element::Struct(group_struct),
                output_cardinality.clone(),
                false,
            ),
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
                            format!(
                                "duplicate field {}",
                                crate::syntax::pychar::py_repr_str(into_name)
                            ),
                            call.function_span("into", into_name),
                        ));
                    }
                    let span = call.function_span("into", into_name);
                    call.set_span(*into_access, span);
                }
                (into_struct.fields.clone(), into_field_lqps)
            };
        let mut fields = key_struct.fields.clone();
        fields.extend(into_fields);
        let mut projection_fields = key_field_lqps;
        projection_fields.extend(into_field_lqps);
        Ok(call.add(
            NodeKind::Projection {
                fields: projection_fields,
                input: Some(group_lqp),
            },
            NqlType::new(
                Element::Struct(StructType::new(fields)),
                output_cardinality,
                false,
            ),
        ))
    }
}

static FLATTEN_POSITIONAL: [Parameter; 1] = [Parameter::value("input")];

/// Concatenates every axis of its input past K into one list, `flatten`.
pub struct FlattenFunction;

impl ListFunction for FlattenFunction {
    fn name(&self) -> &str {
        "flatten"
    }

    fn positional_parameters(&self) -> &[Parameter] {
        &FLATTEN_POSITIONAL
    }

    /// `flatten(x)` concatenates every axis of `x` past the enclosing
    /// context K into one list, with a fresh alignment, once per row of K.
    /// `x` needs at least two axes past K: with one it is already a list per
    /// row of K, and there is nothing to flatten.
    ///
    /// - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` -> `(F,)`
    /// - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` -> `(D, F)`
    /// - error: `flatten(students)`, one axis past K
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let input_lqp = call.argument("input")?.node;
        let input_type = call.plan().ty(input_lqp).clone();
        let context = call.context();
        if input_type.cardinality.len() - context.len().min(input_type.cardinality.len()) < 2 {
            return Err(annotation_error(
                "flatten input has nothing to flatten beneath the enclosing context; \
                 it needs a nested list",
                call.span(),
            ));
        }
        // An optional list is not supported yet; a null inner list adds no
        // elements.
        if is_optional_at(&input_type, context.len()) {
            return Err(unsupported_error(
                "flatten of an optional list is not supported yet",
                call.span(),
            ));
        }
        // Concatenating keeps the elements as they are.
        let mut cardinality = context;
        cardinality.push(Axis::new(Alignment::minted(Minted::Rows), false));
        Ok(call.add(
            NodeKind::Flatten { input: input_lqp },
            NqlType::new(input_type.element.clone(), cardinality, input_type.optional),
        ))
    }
}

static HAS_VALUE_POSITIONAL: [Parameter; 1] = [Parameter::value("operand")];

/// `has_value(x)`: whether `x` is present.
pub struct HasValueFunction;

impl ListFunction for HasValueFunction {
    fn name(&self) -> &str {
        "has_value"
    }

    fn positional_parameters(&self) -> &[Parameter] {
        &HAS_VALUE_POSITIONAL
    }

    /// `has_value(x)` tests `x` once per row of the enclosing context K, and
    /// does not lift over a list: for `ys: list(int)?`, `has_value(ys)` is
    /// one bool.
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let operand = call.argument("operand")?.node;
        let context = call.context();
        if !is_optional_at(call.plan().ty(operand), context.len()) {
            return Err(annotation_error(
                "has_value needs an optional value",
                call.span(),
            ));
        }
        Ok(call.add(
            NodeKind::HasValue { operand },
            NqlType::new(Element::bool(), context, false),
        ))
    }
}
