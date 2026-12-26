//! The checks each node makes on construction: valid nodes build, and each
//! check fires on a broken node. A scan has no checks, so it stands for any
//! input of a given type.

use super::*;
use crate::plan::functions::ScalarSignature;
use crate::plan::node::{aggregate_context_depth, NodeId, NodeKind, Plan};
use crate::stdlib::aggregates::aggregates;
use crate::stdlib::function_catalog;
use crate::stdlib::types::type_catalog;
use crate::types::ty::cardinality_of;
use crate::types::value::{TypeKind, TypeValue};

fn scan(plan: &mut Plan, ty: NqlType) -> NodeId {
    plan.add(
        NodeKind::Scan {
            key: "x".into(),
            request: Default::default(),
        },
        ty,
    )
}

/// A plan with one scan of each type.
fn scans<const N: usize>(types: [NqlType; N]) -> (Plan, [NodeId; N]) {
    let mut plan = Plan::new();
    let ids = types.map(|ty| scan(&mut plan, ty));
    (plan, ids)
}

fn rows() -> Alignment {
    Alignment::catalog("rows")
}

#[test]
#[should_panic(expected = "which is not in the plan")]
fn a_node_reads_only_nodes_of_its_plan() {
    Plan::new().add(NodeKind::Flatten { input: NodeId(7) }, scalar("int"));
}

// --- Literal ----------------------------------------------------------------------

#[test]
#[should_panic(expected = "LiteralNode output is optional")]
fn literal_output_is_not_optional() {
    let value = Value::Int(1);
    Plan::new().add(NodeKind::Literal { value }, optional("int"));
}

fn int_type_value() -> Value {
    Value::Type(std::sync::Arc::new(TypeValue {
        kind: TypeKind::Primitive(prim("int")),
        optional: false,
    }))
}

#[test]
fn a_type_is_a_literal_of_type_type() {
    let value = int_type_value();
    Plan::new().add(NodeKind::Literal { value }, scalar("type"));
}

#[test]
#[should_panic(expected = "does not have type")]
fn a_type_literal_has_type_type() {
    let value = int_type_value();
    Plan::new().add(NodeKind::Literal { value }, scalar("int"));
}

// --- Struct -----------------------------------------------------------------------

#[test]
#[should_panic(expected = "a struct without fields is one struct")]
fn a_struct_without_fields_is_one_struct() {
    Plan::new().add(
        NodeKind::Struct { fields: vec![] },
        at(&[&rows()], strukt(&[])),
    );
}

#[test]
#[should_panic(expected = "StructNode output struct is optional")]
fn a_struct_is_present() {
    let ty = NqlType::structure(vec![], true);
    Plan::new().add(NodeKind::Struct { fields: vec![] }, ty);
}

#[test]
#[should_panic(expected = "StructNode field \"n\"")]
fn struct_fields_start_with_the_output_cardinality() {
    let a = rows();
    let (mut plan, [one]) = scans([scalar("int")]);
    plan.add(
        NodeKind::Struct {
            fields: vec![("n".into(), one)],
        },
        at(&[&a], strukt(&[("n", scalar("int"))])),
    );
}

// --- Projection -------------------------------------------------------------------

fn project(input: NqlType, value: NqlType, depth: usize, output: NqlType) {
    let (mut plan, [input, value]) = scans([input, value]);
    plan.add(
        NodeKind::Projection {
            input,
            value,
            depth,
        },
        output,
    );
}

#[test]
fn a_projection_has_its_values_type() {
    let a = rows();
    project(
        list("int", &[&a]),
        list("text", &[&a]),
        1,
        list("text", &[&a]),
    );
}

#[test]
fn a_projection_of_optional_rows_is_optional_there() {
    let a = rows();
    let input = at(&[&a], optional("int"));
    let output = at(&[&a], optional("text"));
    project(input, list("text", &[&a]), 1, output);
}

#[test]
#[should_panic(expected = "made optional where its input is")]
fn a_projection_cannot_drop_its_inputs_optional() {
    let a = rows();
    let input = at(&[&a], optional("int"));
    project(input, list("text", &[&a]), 1, list("text", &[&a]));
}

#[test]
#[should_panic(expected = "is past its input's cardinality")]
fn a_projection_depth_is_one_of_its_inputs_levels() {
    project(scalar("int"), scalar("int"), 1, scalar("int"));
}

#[test]
#[should_panic(expected = "does not start with its input's")]
fn a_projections_value_is_one_per_row() {
    let a = rows();
    project(list("int", &[&a]), scalar("int"), 1, scalar("int"));
}

// --- ListLiteral ------------------------------------------------------------------

fn list_literal(elements: &[NqlType], depth: usize, output: NqlType) {
    let mut plan = Plan::new();
    let elements = elements
        .iter()
        .map(|ty| scan(&mut plan, ty.clone()))
        .collect();
    plan.add(NodeKind::ListLiteral { elements, depth }, output);
}

#[test]
fn a_list_literal_mints_its_axis() {
    let a = minted(Minted::Literal);
    list_literal(
        &[scalar("int"), optional("int")],
        0,
        at(&[&a], optional("int")),
    );
}

#[test]
#[should_panic(expected = "has no elements")]
fn a_list_literal_has_elements() {
    let a = minted(Minted::Literal);
    list_literal(&[], 0, list("int", &[&a]));
}

#[test]
#[should_panic(expected = "leaves no list axis")]
fn a_list_literals_depth_leaves_its_axis() {
    list_literal(&[scalar("int")], 0, scalar("int"));
}

#[test]
#[should_panic(expected = "have no common type")]
fn a_list_literals_elements_have_a_common_type() {
    let a = minted(Minted::Literal);
    list_literal(&[scalar("int"), scalar("text")], 0, list("int", &[&a]));
}

#[test]
#[should_panic(expected = "is not its elements' common type")]
fn a_list_literal_holds_the_common_type() {
    let a = minted(Minted::Literal);
    list_literal(&[optional("int")], 0, list("int", &[&a]));
}

#[test]
#[should_panic(expected = "list is optional")]
fn a_list_literals_list_is_present() {
    let a = minted(Minted::Literal);
    list_literal(&[scalar("int")], 0, maybe_list(&a, scalar("int")));
}

#[test]
#[should_panic(expected = "not minted as literal")]
fn a_list_literals_axis_is_minted_as_literal() {
    list_literal(&[scalar("int")], 0, list("int", &[&rows()]));
}

#[test]
#[should_panic(expected = "does not mint a fresh alignment")]
fn a_list_literal_does_not_reuse_an_elements_alignment() {
    let a = minted(Minted::Literal);
    let b = minted(Minted::Literal);
    list_literal(&[list("int", &[&a])], 0, list("int", &[&a, &b]));
}

// --- FieldAccess ------------------------------------------------------------------

fn field_access(producer: NqlType, output: NqlType) {
    let (mut plan, [producer]) = scans([producer]);
    plan.add(
        NodeKind::FieldAccess {
            producer,
            field_name: "f".into(),
        },
        output,
    );
}

#[test]
fn a_field_of_an_optional_struct_is_optional() {
    let a = rows();
    let producer = at(
        &[&a],
        NqlType::structure(vec![FieldDef::new("f", scalar("int"))], true),
    );
    field_access(producer, at(&[&a], optional("int")));
}

#[test]
#[should_panic(expected = "does not start with producer")]
fn a_field_access_keeps_the_producers_levels() {
    let producer = at(&[&rows()], strukt(&[("f", scalar("int"))]));
    field_access(producer, scalar("int"));
}

#[test]
#[should_panic(expected = "producer is not a struct")]
fn a_field_access_reads_a_struct() {
    field_access(scalar("int"), scalar("int"));
}

#[test]
#[should_panic(expected = "is not the effective type")]
fn a_field_access_has_the_fields_effective_type() {
    field_access(strukt(&[("f", scalar("int"))]), scalar("text"));
}

// --- Lift -------------------------------------------------------------------------

fn lift(producer: NqlType, donor: NqlType, zip_depth: usize, depth: usize, output: NqlType) {
    let (mut plan, [producer, donor]) = scans([producer, donor]);
    plan.add(
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        },
        output,
    );
}

#[test]
fn a_lift_takes_the_donors_first_levels() {
    let (a, b) = (rows(), rows());
    let donor = list("int", &[&a, &b]);
    lift(scalar("int"), donor.clone(), 0, 1, list("int", &[&a]));
    lift(list("int", &[&a]), donor, 1, 2, list("int", &[&a, &b]));
}

#[test]
#[should_panic(expected = "is past its donor's cardinality")]
fn a_lifts_depth_is_within_the_donor() {
    lift(scalar("int"), scalar("int"), 0, 1, scalar("int"));
}

#[test]
#[should_panic(expected = "leaves no donor level")]
fn a_lift_adds_a_level() {
    let a = rows();
    let donor = list("int", &[&a]);
    lift(donor.clone(), donor.clone(), 1, 1, donor);
}

#[test]
#[should_panic(expected = "differ in their first")]
fn a_lift_zips_shared_levels() {
    let (a, b) = (rows(), rows());
    let donor = list("int", &[&a, &b]);
    lift(list("int", &[&b]), donor.clone(), 1, 2, donor);
}

#[test]
#[should_panic(expected = "inconsistent with producer")]
fn a_lifts_output_is_the_donors_levels_then_the_producers() {
    let a = rows();
    lift(scalar("int"), list("int", &[&a]), 0, 1, scalar("int"));
}

#[test]
#[should_panic(expected = "optional differs from its producer's")]
fn a_lift_keeps_the_element_optional() {
    let a = rows();
    let donor = list("int", &[&a]);
    lift(optional("int"), donor.clone(), 0, 1, donor);
}

// --- Filter -----------------------------------------------------------------------

fn filter(input: NqlType, predicate: NqlType, output: NqlType) {
    let (mut plan, [input, predicate]) = scans([input, predicate]);
    plan.add(NodeKind::Filter { input, predicate }, output);
}

#[test]
fn a_filter_mints_the_filtered_axis() {
    let (a, b, c) = (rows(), rows(), minted(Minted::Rows));
    let input = list("int", &[&a, &b]);
    filter(input, list("bool", &[&a]), list("int", &[&c, &b]));
}

#[test]
#[should_panic(expected = "input has empty cardinality")]
fn a_filters_input_is_a_list() {
    filter(scalar("int"), scalar("bool"), scalar("int"));
}

#[test]
#[should_panic(expected = "does not start input")]
fn a_filters_predicate_starts_its_input() {
    let (a, b) = (rows(), rows());
    let c = minted(Minted::Rows);
    filter(list("int", &[&a]), list("bool", &[&b]), list("int", &[&c]));
}

#[test]
#[should_panic(expected = "does not keep the other axes")]
fn a_filter_keeps_the_other_axes() {
    let a = rows();
    let c = minted(Minted::Rows);
    filter(
        list("int", &[&a]),
        list("bool", &[&a]),
        list("int", &[&c, &c]),
    );
}

#[test]
#[should_panic(expected = "does not mint a fresh alignment")]
fn a_filter_does_not_keep_the_filtered_alignment() {
    let a = rows();
    filter(list("int", &[&a]), list("bool", &[&a]), list("int", &[&a]));
}

#[test]
#[should_panic(expected = "output list optional differs")]
fn a_filtered_list_is_optional_where_the_inputs_is() {
    let a = rows();
    let c = minted(Minted::Rows);
    filter(
        list("int", &[&a]),
        list("bool", &[&a]),
        maybe_list(&c, scalar("int")),
    );
}

#[test]
#[should_panic(expected = "predicate is optional")]
fn a_filters_predicate_is_present() {
    let a = rows();
    let c = minted(Minted::Rows);
    filter(
        list("int", &[&a]),
        at(&[&a], optional("bool")),
        list("int", &[&c]),
    );
}

#[test]
#[should_panic(expected = "not minted as rows")]
fn a_filters_axis_is_minted_as_rows() {
    let (a, b) = (rows(), rows());
    filter(list("int", &[&a]), list("bool", &[&a]), list("int", &[&b]));
}

// --- GroupBy ----------------------------------------------------------------------

/// A group of `{k: int, v: text}` rows by `{k}`: the input, key and output
/// types, which `change` may break.
fn group(change: impl FnOnce(&mut NqlType, &mut NqlType)) {
    let a = rows();
    let mut input = at(
        &[&a],
        strukt(&[("k", scalar("int")), ("v", scalar("text"))]),
    );
    let key = at(&[&a], strukt(&[("k", scalar("int"))]));
    let value = at(&[&minted(Minted::Value)], strukt(&[("v", scalar("text"))]));
    let mut output = at(
        &[&minted(Minted::Groups)],
        strukt(&[("key", strukt(&[("k", scalar("int"))])), ("value", value)]),
    );
    change(&mut input, &mut output);
    let (mut plan, [input, key]) = scans([input, key]);
    plan.add(NodeKind::GroupBy { input, key }, output);
}

/// The fields of the group's output row, mapped by `change`.
fn with_group_field(output: &mut NqlType, name: &str, ty: NqlType) {
    let groups = cardinality_of(output);
    let row = crate::types::ty::struct_element(output);
    let fields: Vec<(&str, NqlType)> = row
        .fields
        .iter()
        .map(|f| {
            let ty = if f.name == name {
                ty.clone()
            } else {
                f.ty.clone()
            };
            (f.name.as_str(), ty)
        })
        .collect();
    *output = crate::types::ty::wrap(strukt(&fields), &groups);
}

#[test]
fn a_group_builds() {
    group(|_, _| {});
}

#[test]
#[should_panic(expected = "groups list is not optional exactly where")]
fn a_groups_list_is_optional_where_its_inputs_is() {
    group(|_, output| output.optional = true);
}

#[test]
#[should_panic(expected = "output key is not its key's element")]
fn a_groups_key_is_the_keys_struct() {
    group(|_, output| with_group_field(output, "key", strukt(&[])));
}

#[test]
#[should_panic(expected = "value is not a list of structs")]
fn a_groups_value_is_a_list_of_structs() {
    group(|_, output| with_group_field(output, "value", scalar("int")));
}

#[test]
#[should_panic(expected = "has fields its input does not")]
fn a_groups_value_has_input_fields() {
    group(|_, output| {
        let value = at(&[&minted(Minted::Value)], strukt(&[("w", scalar("text"))]));
        with_group_field(output, "value", value);
    });
}

#[test]
#[should_panic(expected = "value is not minted as a value")]
fn a_groups_value_is_minted_as_a_value() {
    group(|_, output| {
        let value = at(&[&minted(Minted::Rows)], strukt(&[("v", scalar("text"))]));
        with_group_field(output, "value", value);
    });
}

// --- Flatten ----------------------------------------------------------------------

fn flatten(input: NqlType, output: NqlType) {
    let (mut plan, [input]) = scans([input]);
    plan.add(NodeKind::Flatten { input }, output);
}

#[test]
fn a_flatten_of_an_optional_list_is_optional() {
    let (a, b, c) = (rows(), rows(), minted(Minted::Rows));
    let input = maybe_list(&a, list("int", &[&b]));
    flatten(input, maybe_list(&c, scalar("int")));
}

#[test]
#[should_panic(expected = "differs from input element")]
fn a_flatten_keeps_the_element() {
    let (a, b, c) = (rows(), rows(), minted(Minted::Rows));
    flatten(list("int", &[&a, &b]), list("text", &[&c]));
}

#[test]
#[should_panic(expected = "does not have two axes")]
fn a_flattens_input_has_two_axes_past_the_context() {
    let (a, c) = (rows(), minted(Minted::Rows));
    flatten(list("int", &[&a]), list("int", &[&c]));
}

#[test]
#[should_panic(expected = "not optional exactly where")]
fn a_flattened_list_is_present_where_its_input_is() {
    let (a, b, c) = (rows(), rows(), minted(Minted::Rows));
    flatten(list("int", &[&a, &b]), maybe_list(&c, scalar("int")));
}

#[test]
#[should_panic(expected = "not minted as rows")]
fn a_flattens_axis_is_minted_as_rows() {
    let (a, b, c) = (rows(), rows(), rows());
    flatten(list("int", &[&a, &b]), list("int", &[&c]));
}

// --- Function ---------------------------------------------------------------------

/// `+` over `int`, on arguments of `types`.
fn add(types: &[NqlType], output: NqlType) {
    let plus = function_catalog()
        .function("+")
        .and_then(crate::plan::functions::Function::as_scalar)
        .expect("+");
    let mut plan = Plan::new();
    let arguments = types.iter().map(|ty| scan(&mut plan, ty.clone())).collect();
    let signature = ScalarSignature::new(plus, 0);
    plan.add(
        NodeKind::Function {
            signature,
            arguments,
        },
        output,
    );
}

#[test]
fn a_function_is_optional_where_an_argument_is() {
    add(&[scalar("int"), optional("int")], optional("int"));
}

#[test]
#[should_panic(expected = "has no arguments")]
fn a_function_has_arguments() {
    add(&[], scalar("int"));
}

#[test]
#[should_panic(expected = "does not take its arguments")]
fn a_functions_arguments_fit_its_signature() {
    add(&[scalar("int"), scalar("text")], scalar("int"));
}

#[test]
#[should_panic(expected = "is not its signature's result")]
fn a_functions_output_is_its_result() {
    add(&[scalar("int"), scalar("int")], scalar("float"));
}

#[test]
#[should_panic(expected = "differs from output")]
fn a_functions_arguments_share_the_outputs_axes() {
    let a = rows();
    add(&[list("int", &[&a]), scalar("int")], list("int", &[&a]));
}

#[test]
#[should_panic(expected = "optional exactly where an argument is")]
fn a_function_of_an_optional_argument_is_optional() {
    add(&[scalar("int"), optional("int")], scalar("int"));
}

// --- Aggregate --------------------------------------------------------------------

/// The aggregate `name` of `operand`, typed as for elements of `element`.
fn aggregate(name: &str, element: NqlType, operand: NqlType, output: NqlType) {
    let signature = aggregates()
        .into_iter()
        .find(|a| a.name() == name)
        .expect("an aggregate")
        .signature_for(&element, &type_catalog())
        .expect("a signature");
    let (mut plan, [operand]) = scans([operand]);
    plan.add(NodeKind::Aggregate { signature, operand }, output);
}

#[test]
fn an_aggregate_of_an_optional_list_is_optional() {
    let a = rows();
    let operand = maybe_list(&a, scalar("int"));
    aggregate("count", scalar("int"), operand, optional("int"));
}

#[test]
fn a_single_list_gets_a_picked_alignment() {
    let (a, b, c) = (rows(), rows(), minted(Minted::Picked));
    let element = list("int", &[&b]);
    let operand = list("int", &[&a, &b]);
    aggregate("single", element, operand, list("int", &[&c]));
}

#[test]
#[should_panic(expected = "leaves nothing of operand")]
fn an_aggregate_folds_a_list() {
    aggregate("count", scalar("int"), scalar("int"), scalar("int"));
}

#[test]
#[should_panic(expected = "but the folded list's elements are")]
fn an_aggregates_signature_is_for_its_elements() {
    let a = rows();
    let operand = list("text", &[&a]);
    aggregate("count", scalar("int"), operand, scalar("int"));
}

#[test]
#[should_panic(expected = "is not its signature's result")]
fn an_aggregates_output_is_its_signatures_result() {
    let a = rows();
    aggregate("count", scalar("int"), list("int", &[&a]), scalar("text"));
}

#[test]
#[should_panic(expected = "does not mint a fresh alignment")]
fn a_single_list_leaves_its_rows() {
    let (a, b) = (rows(), rows());
    let element = list("int", &[&b]);
    let operand = list("int", &[&a, &b]);
    aggregate("single", element, operand, list("int", &[&b]));
}

#[test]
fn the_context_of_an_aggregate_is_the_shared_prefix() {
    let (a, b, c) = (rows(), rows(), rows());
    let axes = |ty: NqlType| cardinality_of(&ty);
    let operand = axes(list("int", &[&a, &b]));
    assert_eq!(
        aggregate_context_depth(&axes(list("int", &[&a])), &operand),
        1
    );
    assert_eq!(
        aggregate_context_depth(&axes(list("int", &[&c])), &operand),
        0
    );
}

// --- Cast -------------------------------------------------------------------------

fn cast(operand: NqlType, converting: bool, cast_if: bool, depth: usize, output: NqlType) {
    let conversion = converting.then(|| TestTypes::new().conversions()[0].clone());
    let (mut plan, [operand]) = scans([operand]);
    plan.add(
        NodeKind::Cast {
            operand,
            conversion,
            cast_if,
            depth,
        },
        output,
    );
}

#[test]
fn a_cast_converts_and_keeps_the_axes() {
    let a = rows();
    cast(list("int", &[&a]), true, false, 1, list("float", &[&a]));
    cast(optional("int"), false, false, 0, scalar("int"));
}

#[test]
#[should_panic(expected = "is past its operand's cardinality")]
fn a_casts_depth_is_a_level_of_its_operand() {
    cast(scalar("int"), false, false, 1, scalar("int"));
}

#[test]
#[should_panic(expected = "differs from operand")]
fn a_cast_keeps_the_axes() {
    let a = rows();
    cast(list("int", &[&a]), false, false, 1, scalar("int"));
}

#[test]
#[should_panic(expected = "not optional exactly where its operand is")]
fn a_cast_keeps_the_optionals_above_its_depth() {
    let a = rows();
    let operand = maybe_list(&a, scalar("int"));
    cast(operand, false, false, 1, list("int", &[&a]));
}

#[test]
#[should_panic(expected = "is not optional at its depth")]
fn a_cast_if_is_optional() {
    cast(scalar("int"), false, true, 0, scalar("int"));
}

#[test]
#[should_panic(expected = "does not take its operand")]
fn a_casts_conversion_takes_its_operand() {
    cast(scalar("text"), true, false, 0, scalar("float"));
}

#[test]
#[should_panic(expected = "does not give its output")]
fn a_casts_conversion_gives_its_output() {
    cast(scalar("int"), true, false, 0, scalar("text"));
}

#[test]
#[should_panic(expected = "without a conversion changes")]
fn a_cast_without_a_conversion_keeps_the_element() {
    cast(scalar("int"), false, false, 0, scalar("text"));
}

// --- Coalesce and has_value -------------------------------------------------------

fn coalesce(value: NqlType, fallback: NqlType, output: NqlType) {
    let (mut plan, [value, fallback]) = scans([value, fallback]);
    plan.add(NodeKind::Coalesce { value, fallback }, output);
}

#[test]
fn a_coalesce_is_optional_where_its_fallback_is() {
    coalesce(optional("int"), optional("int"), optional("int"));
}

#[test]
#[should_panic(expected = "value is not optional")]
fn a_coalesces_value_is_optional() {
    coalesce(scalar("int"), scalar("int"), scalar("int"));
}

#[test]
#[should_panic(expected = "differ in cardinality")]
fn a_coalesces_sides_share_the_outputs_axes() {
    let a = rows();
    let value = at(&[&a], optional("int"));
    coalesce(value, scalar("int"), list("int", &[&a]));
}

#[test]
#[should_panic(expected = "optional differs from its fallback's")]
fn a_coalesce_takes_its_fallbacks_optional() {
    coalesce(optional("int"), scalar("int"), optional("int"));
}

#[test]
#[should_panic(expected = "differs from its value's and fallback's")]
fn a_coalesces_element_is_each_sides() {
    coalesce(optional("int"), scalar("text"), scalar("int"));
}

fn has_value(operand: NqlType, output: NqlType) {
    let (mut plan, [operand]) = scans([operand]);
    plan.add(NodeKind::HasValue { operand }, output);
}

#[test]
fn has_value_is_at_the_optional_level() {
    let a = rows();
    has_value(at(&[&a], optional("int")), list("bool", &[&a]));
    has_value(maybe_list(&a, scalar("int")), scalar("bool"));
}

#[test]
#[should_panic(expected = "operand is not optional")]
fn has_value_asks_of_an_optional() {
    has_value(scalar("int"), scalar("bool"));
}

#[test]
#[should_panic(expected = "output is not bool")]
fn has_value_gives_bool() {
    has_value(optional("int"), scalar("int"));
}

#[test]
#[should_panic(expected = "output is optional")]
fn has_values_answer_is_present() {
    has_value(optional("int"), optional("bool"));
}
