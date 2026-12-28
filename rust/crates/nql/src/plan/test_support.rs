//! What the tests of the plan, and of the modules that read plans, build on: a
//! small type catalog (`int`, `float`, `text`, an implicit `int` to `float`),
//! types, operators and aggregates of its own, and a [`Call`] over a plan the
//! test builds.

use std::collections::HashMap;
use std::sync::Arc;

use crate::error::NqlError;
use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::plan::functions::{
    Aggregate, AggregateSignature, Argument, Call, Parameter, ScalarKernel, ScalarOp,
    ScalarSignature, Signature,
};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::syntax::literal_text::LiteralForm;
use crate::syntax::span::Span;
use crate::types::alignment::{Alignment, Origin};
use crate::types::cardinality::{Axis, Cardinality};
use crate::types::nql_type::{
    CatalogPrimitive, ElementKind, FieldDef, Kind, NqlType, PrimitiveType, StructType,
};
use crate::types::value::{Representation, Scalar, Value};

// --- Types -------------------------------------------------------------------

/// The primitive `name`: the language's, or a catalog's.
pub(crate) fn prim(name: &str) -> PrimitiveType {
    PrimitiveType::from_name(name)
}

/// The primitive `name` as a type, not optional.
pub(crate) fn scalar(name: &str) -> NqlType {
    NqlType {
        kind: Kind::Primitive(prim(name)),
        optional: false,
    }
}

pub(crate) fn int_type() -> NqlType {
    scalar("int")
}

pub(crate) fn float_type() -> NqlType {
    scalar("float")
}

pub(crate) fn text_type() -> NqlType {
    scalar("text")
}

pub(crate) fn bool_type() -> NqlType {
    scalar("bool")
}

/// `nql_type` with its outermost level optional.
pub(crate) fn optional(nql_type: NqlType) -> NqlType {
    NqlType {
        kind: nql_type.kind,
        optional: true,
    }
}

/// A struct of `fields`, not optional.
pub(crate) fn struct_of(fields: &[(&str, NqlType)]) -> NqlType {
    let fields = fields
        .iter()
        .map(|(name, field_type)| FieldDef {
            name: name.to_string(),
            field_type: field_type.clone(),
        })
        .collect();
    NqlType {
        kind: Kind::Struct(StructType { fields }),
        optional: false,
    }
}

/// An axis of a new alignment of the catalog entry `path`.
pub(crate) fn axis(path: &str) -> Axis {
    Axis {
        alignment: Alignment::new(Origin::CatalogEntry(path.to_string())),
        optional: false,
    }
}

/// `axis`, whose lists may be null.
pub(crate) fn optional_axis(axis: &Axis) -> Axis {
    Axis {
        alignment: axis.alignment.clone(),
        optional: true,
    }
}

/// `element` under the list levels `axes`.
pub(crate) fn lists(element: NqlType, axes: &[&Axis]) -> NqlType {
    let cardinality: Cardinality = axes.iter().map(|&axis| axis.clone()).collect();
    element.wrap(&cardinality)
}

// --- Nodes -------------------------------------------------------------------

/// An int literal.
pub(crate) fn literal(plan: &mut Plan, value: i64) -> NodeId {
    let kind = NodeKind::Literal {
        value: Scalar::Int(value),
    };
    plan.add(kind, int_type())
}

pub(crate) fn add_scan(plan: &mut Plan, key: &str, nql_type: NqlType) -> NodeId {
    plan.add(NodeKind::Scan { key: key.into() }, nql_type)
}

pub(crate) fn add_struct(plan: &mut Plan, fields: &[(&str, NodeId)], nql_type: NqlType) -> NodeId {
    let fields = fields
        .iter()
        .map(|&(name, child)| (name.to_string(), child))
        .collect();
    plan.add(NodeKind::Struct { fields }, nql_type)
}

// --- Functions ---------------------------------------------------------------

/// A kernel for plans that are not run.
pub(crate) fn no_scalar(_: &[&Value]) -> Result<Value, String> {
    Err("not run".to_string())
}

fn no_aggregate(_: &[Value]) -> Result<Value, String> {
    Err("not run".to_string())
}

/// A signature of one parameter, `operand`, or of two, `left` and `right`.
pub(crate) fn signature(parameters: &[&str], result: &str) -> Signature<ScalarKernel> {
    let names: &[&str] = match parameters.len() {
        1 => &["operand"],
        2 => &["left", "right"],
        count => panic!("no names for {count} parameters"),
    };
    Signature {
        parameters: names
            .iter()
            .zip(parameters)
            .map(|(&name, &of)| Parameter::positional(name, prim(of)))
            .collect(),
        result: prim(result),
        kernel: no_scalar,
    }
}

pub(crate) fn scalar_op(name: &str, signatures: Vec<Signature<ScalarKernel>>) -> Arc<ScalarOp> {
    Arc::new(ScalarOp::new(name, signatures, false))
}

/// `+` over `int` and over `float`.
pub(crate) fn plus() -> Arc<ScalarOp> {
    scalar_op(
        "+",
        vec![
            signature(&["int", "int"], "int"),
            signature(&["float", "float"], "float"),
        ],
    )
}

/// `-` with one operand and with two, over `int` and over `float`.
pub(crate) fn minus() -> Arc<ScalarOp> {
    scalar_op(
        "-",
        vec![
            signature(&["int"], "int"),
            signature(&["int", "int"], "int"),
            signature(&["float", "float"], "float"),
        ],
    )
}

/// The signature of `-` on two ints.
pub(crate) fn minus_int() -> ScalarSignature {
    ScalarSignature::new(minus(), 1)
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum TestAggregate {
    /// Folds a list of bools to a bool.
    All,
    /// Gives its one element, whatever it is.
    Single,
    /// Counts any elements.
    Count,
    /// Folds a list of floats to an optional float; ints are converted first.
    Avg,
}

impl Aggregate for TestAggregate {
    fn name(&self) -> &str {
        match self {
            TestAggregate::All => "all",
            TestAggregate::Single => "single",
            TestAggregate::Count => "count",
            TestAggregate::Avg => "avg",
        }
    }

    fn takes_error_elements(&self) -> bool {
        matches!(self, TestAggregate::All | TestAggregate::Count)
    }

    fn signature_for(
        self: Arc<Self>,
        element: &NqlType,
        type_catalog: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        let unsupported = format!("aggregate '{}' not supported for this type", self.name());
        let (element, result) = match *self {
            TestAggregate::All if *element == bool_type() => (bool_type(), bool_type()),
            TestAggregate::All => return Err(unsupported),
            TestAggregate::Single => (element.clone(), element.clone()),
            TestAggregate::Count => (element.clone(), int_type()),
            TestAggregate::Avg => {
                let target = float_type();
                let converts = type_catalog
                    .implicit_conversion(element.element_kind(), target.element_kind())
                    .is_some();
                let takes = *element == target || converts;
                if !takes {
                    return Err(unsupported);
                }
                (target.clone(), optional(target))
            }
        };
        Ok(AggregateSignature {
            declared_by: self,
            element,
            result,
            kernel: no_aggregate,
        })
    }
}

/// The signature `aggregate` has for `element`.
pub(crate) fn aggregate_signature(
    aggregate: TestAggregate,
    element: &NqlType,
) -> AggregateSignature {
    Arc::new(aggregate)
        .signature_for(element, &TestTypes::new())
        .expect("the aggregate takes the element")
}

// --- The type catalog --------------------------------------------------------

fn int_to_float(value: &Scalar) -> Result<Scalar, String> {
    match value {
        Scalar::Int(value) => Ok(Scalar::Float(*value as f64)),
        other => Err(format!("not an int: {other:?}")),
    }
}

pub(crate) struct TestTypes {
    primitives: Vec<CatalogPrimitive>,
    conversions: Vec<Conversion>,
}

impl TestTypes {
    pub(crate) fn new() -> TestTypes {
        let primitives = ["int", "float", "text"].map(CatalogPrimitive::new);
        TestTypes {
            primitives: primitives.to_vec(),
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
    fn primitives(&self) -> &[CatalogPrimitive] {
        &self.primitives
    }

    fn conversions(&self) -> &[Conversion] {
        &self.conversions
    }

    fn literal(&self, form: LiteralForm, value: &Scalar) -> (NqlType, Scalar) {
        let name = match form {
            LiteralForm::Int => "int",
            LiteralForm::Float => "float",
            LiteralForm::Text => "text",
            LiteralForm::Bool => panic!("a bool literal is the language's"),
        };
        (scalar(name), value.clone())
    }

    fn representation(&self, primitive: &CatalogPrimitive) -> Representation {
        match primitive.name() {
            "int" => Representation::Int,
            "float" => Representation::Float,
            _ => Representation::Text,
        }
    }
}

// --- A call ------------------------------------------------------------------

pub(crate) const CALL_SPAN: Span = Span { start: 0, end: 20 };

/// A `Call` over a plan the test builds: arguments are given by name.
pub(crate) struct MockCall {
    pub(crate) plan: Plan,
    pub(crate) types: TestTypes,
    pub(crate) context: Cardinality,
    pub(crate) parameter_names: Vec<&'static str>,
    pub(crate) arguments: HashMap<&'static str, Argument>,
    /// The spans given to nodes, by a cast, a lift or `set_span`.
    pub(crate) spans: HashMap<NodeId, Span>,
    /// The names of the arguments asked for, in order.
    pub(crate) asked: Vec<String>,
}

impl MockCall {
    pub(crate) fn new(plan: Plan, context: Cardinality) -> MockCall {
        MockCall {
            plan,
            types: TestTypes::new(),
            context,
            parameter_names: Vec::new(),
            arguments: HashMap::new(),
            spans: HashMap::new(),
            asked: Vec::new(),
        }
    }

    /// Gives `node` for the parameter `name`, written at `[start:start + 1]`
    /// where `start` counts the arguments given before it.
    pub(crate) fn with_argument(mut self, name: &'static str, node: NodeId) -> MockCall {
        let start = self.parameter_names.len();
        let span = Span::new(start, start + 1);
        self.parameter_names.push(name);
        self.arguments.insert(name, Argument { node, span });
        self
    }
}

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

    fn parameter_names(&self) -> Vec<&'static str> {
        self.parameter_names.clone()
    }

    fn uses_default_argument(&self, name: &str) -> bool {
        !self.arguments.contains_key(name)
    }

    fn argument(&mut self, name: &str) -> Result<Argument, NqlError> {
        self.asked.push(name.to_string());
        Ok(self.arguments[name])
    }

    fn lift(&mut self, producer: NodeId, donor: NodeId, span: Span) -> NodeId {
        let producer_type = self.plan.output_type(producer).clone();
        let donor_type = self.plan.output_type(donor).clone();
        let (zip_depth, depth) = (producer_type.depth(), donor_type.depth());
        if zip_depth >= depth {
            return producer;
        }
        let output_type = producer_type.element().clone();
        let output_type = output_type.wrap(&donor_type.cardinality());
        let kind = NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        };
        let id = self.plan.add(kind, output_type);
        self.spans.insert(id, span);
        id
    }

    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId {
        let operand_type = self.plan.output_type(operand);
        let element = NqlType {
            kind: ElementKind::Primitive(&conversion.target).to_kind(),
            optional: operand_type.element().optional,
        };
        let output_type = element.wrap(&operand_type.cardinality());
        let kind = NodeKind::Cast {
            operand,
            conversion: conversion.clone(),
            cast_if: false,
        };
        let id = self.plan.add(kind, output_type);
        self.spans.insert(id, span);
        id
    }

    fn apply_argument(
        &mut self,
        _name: &str,
        _to: NodeId,
        _it: Option<NodeId>,
    ) -> Result<NodeId, NqlError> {
        unimplemented!("no function here applies an argument")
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
