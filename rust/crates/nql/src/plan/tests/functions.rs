//! The choice of a signature, a signature list's checks, and which parameters
//! a call binds. The errors a query can reach are in Python's snapshots; a tie
//! is not reachable with the default catalogs.

use std::sync::Arc;

use super::*;
use crate::plan::arguments::call_parameters;
use crate::plan::functions::{
    check_signatures, choose_signature, NoSignature, ScalarFunction, ScalarKernel, Signature,
};
use crate::stdlib::function_catalog;
use crate::syntax::ast::Expression;
use crate::syntax::parser::parse;
use crate::types::element::Kind;

fn no_kernel(_: &[&Value]) -> Result<Value, String> {
    Err("not run".to_string())
}

fn signature(parameters: &[&str]) -> Signature<ScalarKernel> {
    let names = ["left", "right", "third"];
    let parameters: Vec<(&'static str, PrimitiveType)> = names
        .into_iter()
        .zip(parameters)
        .map(|(name, ty)| (name, prim(ty)))
        .collect();
    Signature::new(&parameters, prim("int"), no_kernel as ScalarKernel)
}

fn choose(signatures: &[&[&str]], arguments: &[&str]) -> Result<(usize, usize), NoSignature> {
    let signatures: Vec<_> = signatures.iter().map(|s| signature(s)).collect();
    let arguments: Vec<Kind> = arguments.iter().map(|a| Kind::primitive(a)).collect();
    let arguments: Vec<&Kind> = arguments.iter().collect();
    choose_signature(&signatures, &arguments, &TestTypes::new()).map(|choice| {
        let conversions = choice.conversions.iter().flatten().count();
        (choice.index, conversions)
    })
}

#[test]
fn an_exact_signature_wins_over_a_converting_one() {
    let signatures: &[&[&str]] = &[&["float", "float"], &["int", "int"]];
    assert_eq!(choose(signatures, &["int", "int"]), Ok((1, 0)));
    assert_eq!(choose(signatures, &["int", "float"]), Ok((0, 1)));
    assert_eq!(
        choose(signatures, &["text", "int"]),
        Err(NoSignature::NoneFits)
    );
}

#[test]
fn signatures_with_as_few_conversions_are_a_tie() {
    let signatures: &[&[&str]] = &[&["int", "float"], &["float", "int"]];
    assert_eq!(choose(signatures, &["int", "int"]), Err(NoSignature::Tie));
}

#[test]
fn only_signatures_of_the_arity_are_candidates() {
    let signatures: &[&[&str]] = &[&["int", "int"], &["float"]];
    assert_eq!(choose(signatures, &["int"]), Ok((1, 1)));
}

#[test]
#[should_panic(expected = "a signature is declared twice")]
fn a_signature_is_declared_once() {
    check_signatures("f", &[signature(&["int"]), signature(&["int"])], 1, None);
}

#[test]
#[should_panic(expected = "no signature")]
fn a_function_has_a_signature() {
    ScalarFunction::new("f", Vec::new(), false);
}

/// The message of the error of binding the call `source`.
fn binding_error(source: &str) -> String {
    let Ok(Expression::Call(call)) = parse(source) else {
        panic!("{source} is not a call");
    };
    let function: Arc<_> = function_catalog().function(&call.name).expect("declared");
    call_parameters(
        function.as_ref(),
        call.args.len(),
        &call.named_args,
        call.span,
    )
    .expect_err("the call does not bind")
    .message
}

#[test]
fn a_call_binds_by_its_positional_count_and_names() {
    for (source, message) in [
        ("group(a, by: {}, by: {})", "duplicate argument 'by'"),
        ("group(a, on: {})", "function 'group' has no parameter 'on'"),
        (
            "count(operand: a)",
            "parameter 'operand' of function 'count' is passed by position",
        ),
        (
            "group(a, b)",
            "function 'group' takes 1 positional argument, got 2",
        ),
        ("count()", "function 'count' takes 1 argument, got 0"),
        ("list(a, b, c)", "function 'list' takes 1 argument, got 3"),
    ] {
        assert_eq!(binding_error(source), message, "{source}");
    }
}
