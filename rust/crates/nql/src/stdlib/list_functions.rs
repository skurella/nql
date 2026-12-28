//! `group`, `flatten` and `has_value`: the list functions of
//! `functions/declarations.py` that are not aggregates.

use crate::error::{ErrorKind, NqlError, singleton_message};
use crate::plan::functions::{
    Call, DefaultArgument, Function, Parameter, ParameterList, check_list_function_parameters,
};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;
use crate::types::alignment::{Alignment, Minted, Origin};
use crate::types::cardinality::Axis;
use crate::types::nql_type::{
    ElementKind, FieldDef, Kind, NqlType, PrimitiveType, StructType, effective_field_type,
};

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// The one parameter list of a list function, checked.
fn one_list(parameters: ParameterList) -> [ParameterList; 1] {
    check_list_function_parameters(&parameters);
    [parameters]
}

/// An axis with an alignment minted as `minted`.
fn fresh_axis(minted: Minted, optional: bool) -> Axis {
    Axis {
        alignment: Alignment::new(Origin::Minted(minted)),
        optional,
    }
}

/// A struct of `fields` that is not optional.
fn struct_type(fields: Vec<FieldDef>) -> NqlType {
    NqlType {
        kind: Kind::Struct(StructType { fields }),
        optional: false,
    }
}

/// `node`, or the value a projection step `node` gives, through every
/// projection: `x.(it)` gives `x`'s values.
fn projected_value(plan: &Plan, node: NodeId) -> NodeId {
    match plan.kind(node) {
        NodeKind::Projection { value, .. } => projected_value(plan, *value),
        _ => node,
    }
}

/// Reads each of `fields` of `producer`, a new node per field.
fn read_fields(
    call: &mut dyn Call,
    producer: NodeId,
    fields: &[FieldDef],
) -> Vec<(String, NodeId)> {
    let producer_type = call.plan().output_type(producer).clone();
    fields
        .iter()
        .map(|field| {
            let kind = NodeKind::FieldAccess {
                producer,
                field_name: field.name.clone(),
            };
            let output_type = effective_field_type(&field.field_type, &producer_type);
            (field.name.clone(), call.add(kind, output_type))
        })
        .collect()
}

/// Partitions the immediate elements of its input by a key, `group`.
pub struct GroupFunction {
    parameters: [ParameterList; 1],
}

impl GroupFunction {
    pub fn new() -> GroupFunction {
        let parameters = vec![
            Parameter::positional("input", ()),
            Parameter::named("by", DefaultArgument::AllFields, "{status}"),
            Parameter::named("into", DefaultArgument::ItAsValue, "{n: count(it)}"),
        ];
        GroupFunction {
            parameters: one_list(parameters),
        }
    }
}

impl Default for GroupFunction {
    fn default() -> GroupFunction {
        GroupFunction::new()
    }
}

impl Function for GroupFunction {
    fn name(&self) -> &str {
        "group"
    }

    fn signatures_parameters(&self) -> &[ParameterList] {
        &self.parameters
    }

    /// `group(x, by: {k1, k2})`. The `by:` struct is the key: it is evaluated
    /// per element of `x` like the struct of `x.{...}`, and elements with
    /// equal keys form a group. Each output row is the key's fields spliced
    /// next to `value`. Without `by:` the key is the whole element, as with
    /// `by: {*}`: `group` finds distinct elements and `value` holds each one's
    /// occurrences.
    ///
    /// `group` groups the immediate elements of `x`, once per row of the
    /// enclosing context K, so `x` has exactly one axis past K. At top level
    /// `group(courses.lectures, by: {week})` is an error, since each element is
    /// one course's list of lectures: `group(flatten(courses.lectures), by:
    /// {week})` groups all lectures by week, and inside `courses.{...}`,
    /// `group(lectures, by: {week})` groups each course's.
    ///
    /// `value` rows are the elements without the fields the key carries: an
    /// element field is dropped when `by:` has a field of that name
    /// (docs/language/group.md).
    ///
    /// `into: {...}` builds each group's fields in place of `value`: it is
    /// evaluated once per group, with the key fields in scope and kept before
    /// its own, `it` the group's elements, and the elements' fields in scope as
    /// lists (docs/language/group.md).
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        // The input is built here and the group of it in another frame: a
        // query nests calls as deep as the parser allows, and each level
        // holds this frame.
        let input = call.argument("input")?.node;
        group(call, input)
    }
}

/// The nodes of `group` of `input`.
fn group(call: &mut dyn Call, input: NodeId) -> Result<NodeId, NqlError> {
    let input_type = call.plan().output_type(input).clone();
    let ElementKind::Struct(input_struct) = input_type.element_kind() else {
        return Err(annotation_error("group requires a struct", call.span()));
    };
    let context = call.context();
    if input_type.depth() <= context.len() {
        let message = singleton_message("group", &context);
        return Err(annotation_error(message, call.span()));
    }
    if input_type.depth() > context.len() + 1 {
        return Err(annotation_error(
            "group takes struct elements, but each element here is a list; \
                 flatten first: group(flatten(...), ...)",
            call.span(),
        ));
    }
    if input_type.element().optional {
        return Err(NqlError::new(
            ErrorKind::Unsupported,
            "group of a list with optional elements is not supported yet",
            call.span(),
        ));
    }
    // Of an optional list, the groups are null where the list is.
    let optional_list = input_type.is_optional_at(context.len());

    // Evaluate the key per element.
    let key = call.apply_argument("by", input, None)?;
    let key_struct = call.plan().output_type(key).struct_element().clone();
    check_key(call, input, key, input_struct, &key_struct)?;

    // The group node keeps the key whole, next to `value`, whose rows drop
    // the fields the key carries.
    let kept = input_struct
        .fields
        .iter()
        .filter(|f| key_struct.field(&f.name).is_none());
    let value_axis = fresh_axis(Minted::Value, false);
    let value_type = struct_type(kept.cloned().collect()).wrap(&[value_axis]);
    // The groups partition the input's elements, once per row of the
    // context.
    let mut output_cardinality = context;
    output_cardinality.push(fresh_axis(Minted::Groups, optional_list));
    let key_whole = struct_type(key_struct.fields.clone());
    let group_struct = struct_type(vec![
        FieldDef {
            name: "key".to_string(),
            field_type: key_whole.clone(),
        },
        FieldDef {
            name: "value".to_string(),
            field_type: value_type.clone(),
        },
    ]);
    let group = call.add(
        NodeKind::GroupBy { input, key },
        group_struct.wrap(&output_cardinality),
    );
    let group_type = call.plan().output_type(group).clone();
    let group_key = call.add(
        NodeKind::FieldAccess {
            producer: group,
            field_name: "key".to_string(),
        },
        effective_field_type(&key_whole, &group_type),
    );
    // No query text produced the group node or its `key` read: they span
    // the call.
    call.set_span(group, call.span());
    call.set_span(group_key, call.span());
    let group_value = call.add(
        NodeKind::FieldAccess {
            producer: group,
            field_name: "value".to_string(),
        },
        effective_field_type(&value_type, &group_type),
    );

    // Each output row is the key's fields, then `into:`'s.
    let mut output_fields = read_fields(call, group_key, &key_struct.fields);
    for (name, access) in &output_fields {
        let span = call.function_span("by", name);
        call.set_span(*access, span);
    }

    // A left-out `into:` is `{value: it}`: the group's elements.
    let into_fields = if call.uses_default_argument("into") {
        output_fields.push(("value".to_string(), group_value));
        // No query text produced the `value` read either.
        call.set_span(group_value, call.span());
        vec![FieldDef {
            name: "value".to_string(),
            field_type: value_type,
        }]
    } else {
        // `into:` is applied to the key, once per group: the key's fields
        // are in scope, `it` is the group's elements, and their fields are
        // lists.
        let into = call.apply_argument("into", group_key, Some(group_value))?;
        let into_fields = call
            .plan()
            .output_type(into)
            .struct_element()
            .fields
            .clone();
        for (name, access) in read_fields(call, into, &into_fields) {
            // The key's fields come first in the output row: `into:`
            // cannot write them again.
            if key_struct.field(&name).is_some() {
                let message = format!("duplicate field {}", py_repr_str(&name));
                let span = call.function_span("into", &name);
                return Err(annotation_error(message, span));
            }
            let span = call.function_span("into", &name);
            call.set_span(access, span);
            output_fields.push((name, access));
        }
        into_fields
    };

    // One struct per group; without fields, the struct `{}` lifted to the
    // groups.
    let mut fields = key_struct.fields;
    fields.extend(into_fields);
    let output_type = struct_type(fields).wrap(&output_cardinality);
    if output_fields.is_empty() {
        let (kind, empty_type) = NodeKind::empty_struct();
        let empty_struct = call.add(kind, empty_type);
        call.set_span(empty_struct, call.span());
        let lift = NodeKind::Lift {
            producer: empty_struct,
            donor: group,
            zip_depth: 0,
            depth: output_cardinality.len(),
        };
        return Ok(call.add(lift, output_type));
    }
    let kind = NodeKind::Struct {
        fields: output_fields,
    };
    Ok(call.add(kind, output_type))
}

/// The names of `group`'s key, whose node is `key`, against its input's
/// fields.
fn check_key(
    call: &dyn Call,
    input: NodeId,
    key: NodeId,
    input_struct: &StructType,
    key_struct: &StructType,
) -> Result<(), NqlError> {
    // A key cannot be named `value`, whether written out or expanded by `*`.
    if key_struct.field("value").is_some() {
        return Err(annotation_error(
            "group key 'value' conflicts with group value field",
            call.function_span("by", "value"),
        ));
    }

    // A key named like an element field must be that field, because the field
    // is dropped from `value` rows. This is not a limit of the language: such a
    // key could be computed fine. It guards against a key that silently
    // replaces the element field the user meant to keep. The key's plan
    // decides, however it is spelled: `grade`, `it.grade`, `it.(grade)`,
    // `it.(it).grade`, or a sibling that reads it.
    let plan = call.plan();
    let is_element_field = |name: &str, key_field: NodeId| match plan
        .kind(projected_value(plan, key_field))
    {
        NodeKind::FieldAccess {
            producer,
            field_name,
        } if field_name == name => projected_value(plan, *producer) == projected_value(plan, input),
        _ => false,
    };
    let key_fields: &[(String, NodeId)] = match plan.kind(key) {
        NodeKind::Struct { fields } => fields,
        // `by: {}`, the struct `{}` lifted to the elements.
        NodeKind::Lift { producer, .. } => match plan.kind(*producer) {
            NodeKind::Struct { fields } if fields.is_empty() => fields,
            other => panic!("a group key that is not a struct: {other:?}"),
        },
        other => panic!("a group key that is not a struct: {other:?}"),
    };
    for (name, key_field) in key_fields {
        if input_struct.field(name).is_some() && !is_element_field(name, *key_field) {
            let message = format!(
                "group key {} is not a pure field reference; give the key \
                 another name, e.g. {{k: ...}}",
                py_repr_str(name)
            );
            return Err(annotation_error(message, call.function_span("by", name)));
        }
    }
    Ok(())
}

/// Concatenates every axis of its input past K into one list, `flatten`.
pub struct FlattenFunction {
    parameters: [ParameterList; 1],
}

impl FlattenFunction {
    pub fn new() -> FlattenFunction {
        FlattenFunction {
            parameters: one_list(vec![Parameter::positional("input", ())]),
        }
    }
}

impl Default for FlattenFunction {
    fn default() -> FlattenFunction {
        FlattenFunction::new()
    }
}

impl Function for FlattenFunction {
    fn name(&self) -> &str {
        "flatten"
    }

    fn signatures_parameters(&self) -> &[ParameterList] {
        &self.parameters
    }

    /// `flatten(x)` concatenates every axis of `x` past the enclosing context K
    /// into one list, with a fresh alignment, once per row of K. `x` needs at
    /// least two axes past K: with one it is already a list per row of K, and
    /// there is nothing to flatten.
    ///
    /// - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` -> `(F,)`
    /// - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` -> `(D, F)`
    /// - error: `flatten(students)`, one axis past K
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let input = call.argument("input")?.node;
        let input_type = call.plan().output_type(input);
        let mut cardinality = call.context();
        if input_type.depth() < cardinality.len() + 2 {
            return Err(annotation_error(
                "flatten input has nothing to flatten beneath the enclosing context; \
                 it needs a nested list",
                call.span(),
            ));
        }
        // Of an optional list, the result is null where the list is; a null
        // inner list adds no elements.
        let optional_list = input_type.is_optional_at(cardinality.len());
        // Concatenating keeps the elements as they are.
        cardinality.push(fresh_axis(Minted::Rows, optional_list));
        let output_type = input_type.element().clone().wrap(&cardinality);
        Ok(call.add(NodeKind::Flatten { input }, output_type))
    }
}

/// `has_value(x)`: whether `x` is present.
pub struct HasValueFunction {
    parameters: [ParameterList; 1],
}

impl HasValueFunction {
    pub fn new() -> HasValueFunction {
        HasValueFunction {
            parameters: one_list(vec![Parameter::positional("operand", ())]),
        }
    }
}

impl Default for HasValueFunction {
    fn default() -> HasValueFunction {
        HasValueFunction::new()
    }
}

impl Function for HasValueFunction {
    fn name(&self) -> &str {
        "has_value"
    }

    fn signatures_parameters(&self) -> &[ParameterList] {
        &self.parameters
    }

    /// `has_value(x)` tests the outermost `?` of `x` going inward from the
    /// enclosing context K: once per row of K where `x` is optional there, or
    /// on a list that is not optional, once per value at its first optional
    /// level. For `ys: list(int)?`, `has_value(ys)` is one bool; for `marks:
    /// list(int?)`, one bool per mark.
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let operand = call.argument("operand")?.node;
        let context_depth = call.context().len();
        let operand_type = call.plan().output_type(operand);
        let Some(depth) = operand_type.outermost_optional_depth(context_depth) else {
            return Err(annotation_error(
                "has_value needs an optional value",
                call.span(),
            ));
        };
        let element = NqlType {
            kind: Kind::Primitive(PrimitiveType::Bool),
            optional: false,
        };
        let output_type = element.wrap(&operand_type.cardinality()[..depth]);
        Ok(call.add(NodeKind::HasValue { operand }, output_type))
    }
}
