//! Tests of the plan: nodes and their checks, text, and the function
//! declarations. They share a tiny type catalog (`int`, `float`, `text`, an
//! implicit `int` to `float`) and test-only operators and aggregates.

mod format;
mod functions;
mod nodes;

use std::collections::HashMap;
use std::sync::Arc;

use crate::error::NqlError;
use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::plan::functions::{
    Aggregate, AggregateKernel, AggregateSignature, Argument, BinaryKernel, BinaryOp, Call,
    OpSignature, Signature,
};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::syntax::span::Span;
use crate::types::cardinality::{Alignment, Axis, Cardinality};
use crate::types::element::{Element, FieldDef, PrimitiveType, StructType};
use crate::types::ty::NqlType;
use crate::types::value::{LiteralForm, Value};

pub(crate) fn prim(name: &str) -> PrimitiveType {
    PrimitiveType::new(name)
}

pub(crate) fn scalar(name: &str) -> NqlType {
    NqlType::new(Element::primitive(name), vec![], false)
}

pub(crate) fn optional_scalar(name: &str) -> NqlType {
    NqlType::new(Element::primitive(name), vec![], true)
}

/// `name @ (alignments...)`, no list optional.
pub(crate) fn list(name: &str, alignments: &[&Alignment]) -> NqlType {
    NqlType::new(
        Element::primitive(name),
        alignments
            .iter()
            .map(|a| Axis::new((*a).clone(), false))
            .collect(),
        false,
    )
}

pub(crate) fn axes(alignments: &[&Alignment]) -> Cardinality {
    alignments
        .iter()
        .map(|a| Axis::new((*a).clone(), false))
        .collect()
}

pub(crate) fn strukt(fields: &[(&str, NqlType)], cardinality: Cardinality) -> NqlType {
    NqlType::new(
        Element::Struct(StructType::new(
            fields
                .iter()
                .map(|(name, ty)| FieldDef::new(name, ty.clone()))
                .collect(),
        )),
        cardinality,
        false,
    )
}

fn int_to_float(value: &Value) -> Result<Value, String> {
    match value {
        Value::Int(i) => Ok(Value::Float(*i as f64)),
        other => Err(format!("not an int: {other:?}")),
    }
}

pub(crate) struct TestTypes {
    primitives: Vec<PrimitiveType>,
    conversions: Vec<Conversion>,
}

impl TestTypes {
    pub(crate) fn new() -> TestTypes {
        TestTypes {
            primitives: vec![prim("int"), prim("float"), prim("text")],
            conversions: vec![Conversion::new(
                prim("int"),
                prim("float"),
                true,
                int_to_float,
            )],
        }
    }
}

impl TypeCatalog for TestTypes {
    fn primitives(&self) -> &[PrimitiveType] {
        &self.primitives
    }

    fn conversions(&self) -> &[Conversion] {
        &self.conversions
    }

    fn literal(&self, form: LiteralForm, value: &Value) -> (NqlType, Value) {
        let name = match form {
            LiteralForm::Int => "int",
            LiteralForm::Float => "float",
            LiteralForm::Text => "text",
            LiteralForm::Bool => panic!("a bool literal is the language's"),
        };
        (scalar(name), value.clone())
    }
}

fn no_binary(_: &Value, _: &Value) -> Result<Value, String> {
    Err("not run".to_string())
}

fn no_aggregate(_: &[Value]) -> Result<Value, String> {
    Err("not run".to_string())
}

pub(crate) fn binary_signature(params: [&str; 2], result: &str) -> Signature<BinaryKernel> {
    Signature {
        parameters: vec![prim(params[0]), prim(params[1])],
        result: prim(result),
        kernel: no_binary,
    }
}

/// The test operator `>=` over `int`, `int` and `float`, `float`.
pub(crate) fn ge_op() -> Arc<BinaryOp> {
    Arc::new(BinaryOp::new(
        ">=",
        false,
        vec![
            binary_signature(["int", "int"], "bool"),
            binary_signature(["float", "float"], "bool"),
        ],
    ))
}

pub(crate) fn ge_int() -> OpSignature<BinaryOp> {
    OpSignature::new(ge_op(), 0)
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum AggKind {
    /// Folds a list of non-optional bool to bool.
    All,
    /// Gives its one element, whatever it is.
    Single,
    /// Counts any elements.
    Count,
    /// Folds a list of non-optional float to float; ints are converted first.
    Avg,
}

pub(crate) struct TestAggregate {
    pub(crate) name: &'static str,
    pub(crate) kind: AggKind,
}

impl TestAggregate {
    pub(crate) fn new(name: &'static str, kind: AggKind) -> Arc<TestAggregate> {
        Arc::new(TestAggregate { name, kind })
    }
}

impl Aggregate for TestAggregate {
    fn name(&self) -> &str {
        self.name
    }

    fn takes_error_elements(&self) -> bool {
        matches!(self.kind, AggKind::All | AggKind::Count)
    }

    fn signature_for(
        self: Arc<Self>,
        element: &NqlType,
        types: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        let kernel: AggregateKernel = no_aggregate;
        let name = self.name;
        match self.kind {
            AggKind::All => {
                if !element.element.is_primitive(&PrimitiveType::bool()) {
                    return Err(format!("aggregate '{name}' not supported for this type"));
                }
                Ok(AggregateSignature {
                    declared_by: self,
                    element: scalar("bool"),
                    result: scalar("bool"),
                    kernel,
                })
            }
            AggKind::Single => Ok(AggregateSignature {
                declared_by: self,
                element: element.clone(),
                result: element.clone(),
                kernel,
            }),
            AggKind::Count => Ok(AggregateSignature {
                declared_by: self,
                element: element.clone(),
                result: scalar("int"),
                kernel,
            }),
            AggKind::Avg => {
                let target = scalar("float");
                if element.element != target.element
                    && types
                        .implicit_conversion(&element.element, &target.element)
                        .is_none()
                {
                    return Err(format!("aggregate '{name}' not supported for this type"));
                }
                Ok(AggregateSignature {
                    declared_by: self,
                    element: target.clone(),
                    result: NqlType::new(target.element, vec![], true),
                    kernel,
                })
            }
        }
    }
}

/// A `Call` over a plan the test builds: arguments are given by name.
pub(crate) struct MockCall {
    pub(crate) plan: Plan,
    pub(crate) types: TestTypes,
    pub(crate) context: Cardinality,
    pub(crate) arguments: HashMap<String, Argument>,
    pub(crate) spans: HashMap<NodeId, Span>,
    pub(crate) casts: Vec<NodeId>,
}

impl MockCall {
    pub(crate) fn new(plan: Plan, context: Cardinality) -> MockCall {
        MockCall {
            plan,
            types: TestTypes::new(),
            context,
            arguments: HashMap::new(),
            spans: HashMap::new(),
            casts: Vec::new(),
        }
    }

    pub(crate) fn with_argument(mut self, name: &str, node: NodeId, span: Span) -> MockCall {
        self.arguments
            .insert(name.to_string(), Argument { node, span });
        self
    }
}

pub(crate) const CALL_SPAN: Span = Span { start: 0, end: 20 };

impl Call for MockCall {
    fn span(&self) -> Span {
        CALL_SPAN
    }

    fn context(&self) -> Cardinality {
        self.context.clone()
    }

    fn type_catalog(&self) -> &dyn TypeCatalog {
        &self.types
    }

    fn uses_default_argument(&self, name: &str) -> bool {
        !self.arguments.contains_key(name)
    }

    fn argument(&mut self, name: &str) -> Result<Argument, NqlError> {
        Ok(*self.arguments.get(name).expect("argument given"))
    }

    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId {
        let operand_type = self.plan.ty(operand).clone();
        let output = NqlType::new(
            Element::Primitive(conversion.target.clone()),
            operand_type.cardinality.clone(),
            operand_type.optional,
        );
        let id = self.plan.add(
            NodeKind::Cast {
                operand,
                conversion: conversion.clone(),
                cast_if: false,
            },
            output,
        );
        self.spans.insert(id, span);
        self.casts.push(id);
        id
    }

    fn apply_argument(
        &mut self,
        _name: &str,
        _to: NodeId,
        _it: Option<NodeId>,
    ) -> Result<NodeId, NqlError> {
        unimplemented!("no function argument in these tests")
    }

    fn set_span(&mut self, node: NodeId, span: Span) {
        self.spans.insert(node, span);
    }

    fn function_span(&self, _name: &str, _field: &str) -> Span {
        CALL_SPAN
    }

    fn plan(&self) -> &Plan {
        &self.plan
    }

    fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId {
        self.plan.add(kind, output_type)
    }
}
