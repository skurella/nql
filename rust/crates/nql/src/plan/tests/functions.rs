//! Signature choice, the type catalog's checks, `AggregateFunction::build`.

use super::*;
use crate::error::ErrorKind;
use crate::plan::catalog::{check_type_catalog, SchemaCatalog};
use crate::plan::format::{format_lqp, TypeFormatter};
use crate::plan::functions::{
    choose_signature, AggregateFunction, FunctionCatalog, ListFunction, NoSignature,
};
use crate::types::cardinality::Minted;

fn elements(names: &[&str]) -> Vec<Element> {
    names.iter().map(|n| Element::primitive(n)).collect()
}

fn signatures(rows: &[([&str; 2], &str)]) -> Vec<Signature<BinaryKernel>> {
    rows.iter().map(|(p, r)| binary_signature(*p, r)).collect()
}

#[test]
fn choose_signature_exact_match_wins_over_a_conversion() {
    let types = TestTypes::new();
    let offered = signatures(&[(["float", "float"], "bool"), (["int", "int"], "bool")]);
    let choice = choose_signature(&offered, &elements(&["int", "int"]), &types).unwrap();
    assert_eq!(choice.index, 1);
    assert!(choice.conversions.iter().all(|c| c.is_none()));
}

#[test]
fn choose_signature_converts_with_one_implicit_conversion() {
    let types = TestTypes::new();
    let offered = signatures(&[(["float", "float"], "bool"), (["text", "text"], "bool")]);
    let choice = choose_signature(&offered, &elements(&["int", "float"]), &types).unwrap();
    assert_eq!(choice.index, 0);
    let conversion = choice.conversions[0].as_ref().unwrap();
    assert_eq!(conversion.source, prim("int"));
    assert_eq!(conversion.target, prim("float"));
    assert!(choice.conversions[1].is_none());
}

#[test]
fn choose_signature_ties_and_misses() {
    let types = TestTypes::new();
    // `int, int` needs one conversion for either signature.
    let tied = signatures(&[(["int", "float"], "bool"), (["float", "int"], "bool")]);
    assert_eq!(
        choose_signature(&tied, &elements(&["int", "int"]), &types).unwrap_err(),
        NoSignature::Tie
    );
    let offered = signatures(&[(["int", "int"], "bool")]);
    // float does not convert to int, and text to nothing.
    assert_eq!(
        choose_signature(&offered, &elements(&["float", "int"]), &types).unwrap_err(),
        NoSignature::NoneFits
    );
    assert_eq!(
        choose_signature(&offered, &elements(&["text", "text"]), &types).unwrap_err(),
        NoSignature::NoneFits
    );
    // A struct argument fits nothing.
    let struct_element = strukt(&[], vec![]).element;
    assert_eq!(
        choose_signature(&offered, &[struct_element.clone(), struct_element], &types).unwrap_err(),
        NoSignature::NoneFits
    );
}

#[test]
#[should_panic(expected = "a signature is declared twice")]
fn operators_reject_duplicate_signatures() {
    BinaryOp::new(
        "+",
        false,
        signatures(&[(["int", "int"], "int"), (["int", "int"], "float")]),
    );
}

#[test]
#[should_panic(expected = "takes 2 parameter(s), not 1")]
fn operators_reject_the_wrong_arity() {
    crate::plan::functions::UnaryOp::new(
        "-",
        vec![Signature {
            parameters: vec![prim("int"), prim("int")],
            result: prim("int"),
            kernel: |_: &Value| Ok(Value::Null),
        }],
    );
}

#[test]
fn the_test_type_catalog_is_valid_and_resolves_conversions() {
    let types = TestTypes::new();
    check_type_catalog(&types);
    assert!(types.conversion(&prim("int"), &prim("float")).is_some());
    assert!(types.conversion(&prim("float"), &prim("int")).is_none());
    assert!(types
        .implicit_conversion(&Element::primitive("int"), &Element::primitive("float"))
        .is_some());
    assert!(types
        .implicit_conversion(&strukt(&[], vec![]).element, &Element::primitive("float"))
        .is_none());
}

struct Reserved(Vec<PrimitiveType>, Vec<Conversion>);

impl TypeCatalog for Reserved {
    fn primitives(&self) -> &[PrimitiveType] {
        &self.0
    }
    fn conversions(&self) -> &[Conversion] {
        &self.1
    }
    fn literal(&self, _: LiteralForm, value: &Value) -> (NqlType, Value) {
        (scalar("int"), value.clone())
    }
}

#[test]
#[should_panic(expected = "reserved names declared as primitives")]
fn type_catalogs_reject_reserved_names() {
    check_type_catalog(&Reserved(vec![prim("int"), prim("list")], vec![]));
}

#[test]
#[should_panic(expected = "a primitive is declared twice")]
fn type_catalogs_reject_duplicate_primitives() {
    check_type_catalog(&Reserved(vec![prim("int"), prim("int")], vec![]));
}

#[test]
#[should_panic(expected = "conversion end float is not declared")]
fn type_catalogs_reject_conversions_between_undeclared_primitives() {
    let conversion = Conversion::new(prim("int"), prim("float"), true, |v| Ok(v.clone()));
    check_type_catalog(&Reserved(vec![prim("int")], vec![conversion]));
}

#[test]
#[should_panic(expected = "a conversion of int to itself")]
fn conversions_reject_the_same_end_twice() {
    Conversion::new(prim("int"), prim("int"), true, |v| Ok(v.clone()));
}

#[test]
fn schema_catalog_keeps_registration_order() {
    let mut catalog = SchemaCatalog::new();
    catalog.register("b", scalar("int"), Value::Int(1));
    catalog.register("a", scalar("text"), Value::Text("x".into()));
    catalog.register("b", scalar("float"), Value::Float(2.0));
    assert_eq!(catalog.names(), ["b", "a"]);
    assert!(catalog.contains("a"));
    assert!(!catalog.contains("c"));
    assert_eq!(catalog.get_type("b"), Some(&scalar("float")));
    assert_eq!(catalog.get_value("b"), Some(&Value::Float(2.0)));
}

#[test]
fn function_catalog_looks_up_by_name_and_symbol() {
    let mut catalog = FunctionCatalog::new();
    catalog.functions.insert(
        "single".into(),
        Arc::new(AggregateFunction(TestAggregate::new(
            "single",
            AggKind::Single,
        ))),
    );
    catalog.binary.insert(">=".into(), ge_op());
    assert!(catalog.function("single").is_some());
    assert!(catalog.function("nope").is_none());
    assert_eq!(catalog.binary_operator(">=").name, ">=");
}

// --- AggregateFunction::build ----------------------------------------------------

fn function(name: &'static str, kind: AggKind) -> AggregateFunction {
    AggregateFunction(TestAggregate::new(name, kind))
}

const ARG_SPAN: Span = Span { start: 4, end: 10 };

fn scan_of(plan: &mut Plan, name: &str, ty: NqlType) -> NodeId {
    plan.add(NodeKind::Scan { key: name.into() }, ty)
}

#[test]
fn aggregate_build_folds_the_first_axis_at_top_level() {
    let xs = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let operand = scan_of(&mut plan, "xs", list("bool", &[&xs]));
    let mut call = MockCall::new(plan, vec![]).with_argument("operand", operand, ARG_SPAN);
    let id = function("all", AggKind::All).build(&mut call).unwrap();
    assert_eq!(call.plan.ty(id), &scalar("bool"));
    assert!(call.casts.is_empty());
    let mut formatter = TypeFormatter::new();
    assert_eq!(
        format_lqp(&call.plan, id, &mut formatter),
        "%0 = scan \"xs\" : bool @ (A,)\n%1 = aggregate all %0 : bool\n"
    );
}

#[test]
fn aggregate_build_keeps_the_enclosing_context_and_picks_fresh_lists() {
    let courses = Alignment::catalog("courses");
    let lectures = Alignment::catalog("courses.lectures");
    let mut plan = Plan::new();
    let operand = scan_of(&mut plan, "ls", list("int", &[&courses, &lectures]));
    // `single` of a list per course, inside K = (courses,): the elements
    // are ints, so the result is one int per course.
    let mut call =
        MockCall::new(plan, axes(&[&courses])).with_argument("operand", operand, ARG_SPAN);
    let id = function("single", AggKind::Single)
        .build(&mut call)
        .unwrap();
    assert_eq!(
        call.plan.ty(id),
        &NqlType::new(Element::primitive("int"), axes(&[&courses]), false)
    );
    assert_eq!(call.plan.context_depth(id), 1);

    // `single` of a list of lists gives a list, with a fresh first alignment.
    let inner = Alignment::catalog("inner");
    let mut plan = Plan::new();
    let operand = scan_of(&mut plan, "ls", list("int", &[&courses, &lectures, &inner]));
    let mut call =
        MockCall::new(plan, axes(&[&courses])).with_argument("operand", operand, ARG_SPAN);
    let id = function("single", AggKind::Single)
        .build(&mut call)
        .unwrap();
    let output = call.plan.ty(id);
    assert_eq!(output.cardinality.len(), 2);
    assert_eq!(output.cardinality[0].alignment, courses);
    assert_eq!(
        output.cardinality[1].alignment.minted_as(),
        Some(Minted::Picked)
    );
    assert_eq!(call.plan.context_depth(id), 1);
}

#[test]
fn aggregate_build_casts_the_operand_where_the_signature_takes_it_converted() {
    let xs = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let operand = scan_of(&mut plan, "xs", list("int", &[&xs]));
    let mut call = MockCall::new(plan, vec![]).with_argument("operand", operand, ARG_SPAN);
    let id = function("avg", AggKind::Avg).build(&mut call).unwrap();
    assert_eq!(call.casts.len(), 1);
    assert_eq!(call.spans[&call.casts[0]], ARG_SPAN);
    let output = call.plan.ty(id);
    assert_eq!(output.element, Element::primitive("float"));
    assert!(output.optional);
    let mut formatter = TypeFormatter::new();
    assert_eq!(
        format_lqp(&call.plan, id, &mut formatter),
        "%0 = scan \"xs\" : int @ (A,)\n%1 = cast %0 to float : float @ (A,)\n\
         %2 = aggregate avg %1 : float?\n"
    );
}

#[test]
fn aggregate_build_errors() {
    let xs = Alignment::catalog("xs");

    // Nothing to fold beneath the context.
    let mut plan = Plan::new();
    let operand = scan_of(&mut plan, "n", scalar("bool"));
    let mut call = MockCall::new(plan, vec![]).with_argument("operand", operand, ARG_SPAN);
    let error = function("all", AggKind::All).build(&mut call).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Annotation);
    assert_eq!(error.span, CALL_SPAN);
    assert_eq!(
        error.message,
        "aggregate 'all' operand has nothing to fold beneath the enclosing context"
    );

    // An optional list is not supported yet.
    let mut plan = Plan::new();
    let optional_list = NqlType::new(
        Element::primitive("bool"),
        vec![Axis::new(xs.clone(), true)],
        false,
    );
    let operand = scan_of(&mut plan, "xs", optional_list);
    let mut call = MockCall::new(plan, vec![]).with_argument("operand", operand, ARG_SPAN);
    let error = function("all", AggKind::All).build(&mut call).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(
        error.message,
        "aggregate 'all' of an optional list is not supported yet"
    );

    // The aggregate has no signature for the element.
    let mut plan = Plan::new();
    let operand = scan_of(&mut plan, "xs", list("text", &[&xs]));
    let mut call = MockCall::new(plan, vec![]).with_argument("operand", operand, ARG_SPAN);
    let error = function("all", AggKind::All).build(&mut call).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Annotation);
    assert_eq!(error.message, "aggregate 'all' not supported for this type");
}

#[test]
fn aggregate_function_declares_its_operand() {
    let f = function("count", AggKind::Count);
    assert_eq!(ListFunction::name(&f), "count");
    assert_eq!(f.positional_parameters().len(), 1);
    assert_eq!(f.positional_parameters()[0].name, "operand");
    assert!(f.named_parameters().is_empty());
}
