//! Functions and operators: signatures and their choice, the declarations of
//! operators, aggregates and list functions, and the function catalog.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::syntax::span::Span;
use crate::types::alignments::with_fresh_first_lists;
use crate::types::cardinality::{Cardinality, Minted};
use crate::types::element::{Element, PrimitiveType};
use crate::types::ty::{is_optional_at, relative_field_type, NqlType};
use crate::types::value::Value;

// --- Signatures --------------------------------------------------------------

/// A binary operator's implementation: it gets present, non-error scalars,
/// except for an operator with `takes_nulls`, whose kernel sees null and
/// error operands and decides. An `Err` becomes an error value.
pub type BinaryKernel = fn(&Value, &Value) -> Result<Value, String>;
pub type UnaryKernel = fn(&Value) -> Result<Value, String>;
/// An aggregate's implementation: folds the elements of a list.
pub type AggregateKernel = fn(&[Value]) -> Result<Value, String>;

/// An operator declared for one list of parameter element types: the
/// element type of each parameter, the result's element type, and the
/// implementation. Whether the result is optional is decided as for any call
/// of it: an operand that is null.
#[derive(Clone, Debug)]
pub struct Signature<K> {
    pub parameters: Vec<PrimitiveType>,
    pub result: PrimitiveType,
    pub kernel: K,
}

/// Each signature has `arity` parameters, and no two have the same.
pub fn check_signatures<K>(owner: &str, signatures: &[Signature<K>], arity: usize) {
    for signature in signatures {
        assert!(
            signature.parameters.len() == arity,
            "{owner}: signature {:?} takes {} parameter(s), not {arity}",
            signature.parameters,
            signature.parameters.len()
        );
    }
    let distinct: HashSet<&Vec<PrimitiveType>> = signatures.iter().map(|s| &s.parameters).collect();
    assert!(
        distinct.len() == signatures.len(),
        "{owner}: a signature is declared twice"
    );
}

/// An operator: a name and signatures of one kernel type.
pub trait Operator {
    type Kernel: 'static;
    fn name(&self) -> &str;
    fn signatures(&self) -> &[Signature<Self::Kernel>];
}

/// A binary operator, declared by the signatures of the pairs of element
/// types it applies to. The result cardinality is decided separately, by the
/// LQP builder.
#[derive(Clone, Debug)]
pub struct BinaryOp {
    pub name: String,
    pub takes_nulls: bool,
    pub signatures: Vec<Signature<BinaryKernel>>,
}

impl BinaryOp {
    pub fn new(
        name: &str,
        takes_nulls: bool,
        signatures: Vec<Signature<BinaryKernel>>,
    ) -> BinaryOp {
        check_signatures(name, &signatures, 2);
        BinaryOp {
            name: name.to_string(),
            takes_nulls,
            signatures,
        }
    }
}

impl Operator for BinaryOp {
    type Kernel = BinaryKernel;
    fn name(&self) -> &str {
        &self.name
    }
    fn signatures(&self) -> &[Signature<BinaryKernel>] {
        &self.signatures
    }
}

/// A unary operator, declared by the signatures of the element types it
/// applies to. The result has the operand's cardinality.
#[derive(Clone, Debug)]
pub struct UnaryOp {
    pub name: String,
    pub signatures: Vec<Signature<UnaryKernel>>,
}

impl UnaryOp {
    pub fn new(name: &str, signatures: Vec<Signature<UnaryKernel>>) -> UnaryOp {
        check_signatures(name, &signatures, 1);
        UnaryOp {
            name: name.to_string(),
            signatures,
        }
    }
}

impl Operator for UnaryOp {
    type Kernel = UnaryKernel;
    fn name(&self) -> &str {
        &self.name
    }
    fn signatures(&self) -> &[Signature<UnaryKernel>] {
        &self.signatures
    }
}

/// What an LQP node holds of an operator's signature: the operator, and
/// which of its signatures.
#[derive(Debug)]
pub struct OpSignature<Op> {
    pub op: Arc<Op>,
    pub index: usize,
}

impl<Op> Clone for OpSignature<Op> {
    fn clone(&self) -> Self {
        OpSignature {
            op: self.op.clone(),
            index: self.index,
        }
    }
}

impl<Op: Operator> OpSignature<Op> {
    pub fn new(op: Arc<Op>, index: usize) -> OpSignature<Op> {
        assert!(
            index < op.signatures().len(),
            "{} has no signature {index}",
            op.name()
        );
        OpSignature { op, index }
    }

    /// The signature chosen.
    pub fn signature(&self) -> &Signature<Op::Kernel> {
        &self.op.signatures()[self.index]
    }

    /// The operator's name.
    pub fn name(&self) -> &str {
        self.op.name()
    }
}

/// The signature chosen for a call (by index into the signatures offered),
/// and per argument the conversion declared implicit that it needs, or None
/// where the argument's element is the parameter's type.
#[derive(Clone, Debug)]
pub struct SignatureChoice {
    pub index: usize,
    pub conversions: Vec<Option<Conversion>>,
}

impl SignatureChoice {
    pub fn new(
        parameters: &[PrimitiveType],
        index: usize,
        conversions: Vec<Option<Conversion>>,
    ) -> SignatureChoice {
        assert!(
            conversions.len() == parameters.len(),
            "{} conversions for parameters {parameters:?}",
            conversions.len()
        );
        for (conversion, parameter) in conversions.iter().zip(parameters) {
            if let Some(conversion) = conversion {
                assert!(
                    conversion.implicit,
                    "an implicit cast of a conversion not declared implicit"
                );
                assert!(
                    &conversion.target == parameter,
                    "a conversion to {} for a parameter {}",
                    conversion.target.name(),
                    parameter.name()
                );
            }
        }
        SignatureChoice { index, conversions }
    }

    fn conversion_count(&self) -> usize {
        self.conversions.iter().filter(|c| c.is_some()).count()
    }
}

/// Why no signature is chosen for a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSignature {
    /// No signature takes the arguments, as they are or converted.
    NoneFits,
    /// Several take them with the same, fewest, conversions.
    Tie,
}

/// The signature for a call whose arguments have these element types. A
/// signature fits when each argument is its parameter's type or converts to
/// it by one conversion declared implicit; chains are not followed. Of those
/// that fit, the one needing the fewest conversions in total is chosen, so
/// an exact match wins; several with the fewest are a tie.
pub fn choose_signature<K>(
    signatures: &[Signature<K>],
    arguments: &[Element],
    type_catalog: &dyn TypeCatalog,
) -> Result<SignatureChoice, NoSignature> {
    let mut fits: Vec<SignatureChoice> = Vec::new();
    for (index, signature) in signatures.iter().enumerate() {
        assert!(
            signature.parameters.len() == arguments.len(),
            "signature {:?} for {} argument(s)",
            signature.parameters,
            arguments.len()
        );
        let mut conversions: Vec<Option<Conversion>> = Vec::new();
        let mut fitting = true;
        for (argument, parameter) in arguments.iter().zip(&signature.parameters) {
            if argument.is_primitive(parameter) {
                conversions.push(None);
            } else if let Some(conversion) =
                type_catalog.implicit_conversion(argument, &Element::Primitive(parameter.clone()))
            {
                conversions.push(Some(conversion));
            } else {
                fitting = false;
                break;
            }
        }
        if fitting {
            fits.push(SignatureChoice::new(
                &signature.parameters,
                index,
                conversions,
            ));
        }
    }
    let Some(fewest) = fits.iter().map(SignatureChoice::conversion_count).min() else {
        return Err(NoSignature::NoneFits);
    };
    let mut best = fits
        .into_iter()
        .filter(|choice| choice.conversion_count() == fewest);
    let first = best.next().expect("a choice has the fewest conversions");
    if best.next().is_some() {
        return Err(NoSignature::Tie);
    }
    Ok(first)
}

// --- Aggregates ----------------------------------------------------------------

/// An aggregate: it folds a list to one value, through the implementation of
/// its signature for the list's elements (`signature_for`).
pub trait Aggregate: Send + Sync {
    fn name(&self) -> &str;

    /// Whether the implementation gets elements that are error values and
    /// decides itself what they mean, as `count`, `any` and `all` do;
    /// otherwise an error element makes the aggregate that error.
    fn takes_error_elements(&self) -> bool;

    /// The aggregate's signature for `element`, the type of one element of
    /// the folded list relative to it, or a message saying why there is none.
    /// The signature's `element` is the one it takes: `element` itself, or,
    /// where `element` must be converted first by a conversion `types`
    /// declares implicit (`avg` of ints), the type it is converted to.
    fn signature_for(
        self: Arc<Self>,
        element: &NqlType,
        types: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String>;
}

impl fmt::Debug for dyn Aggregate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Aggregate({})", self.name())
    }
}

/// An aggregate's signature for one type of element, which
/// `Aggregate::signature_for` gives and an aggregate node holds: the
/// aggregate that declares it, the type of one element it folds, relative to
/// the folded list (after an implicit cast where there is one), the type of
/// the result, one per row of the enclosing context, and the implementation.
#[derive(Clone)]
pub struct AggregateSignature {
    pub declared_by: Arc<dyn Aggregate>,
    pub element: NqlType,
    pub result: NqlType,
    pub kernel: AggregateKernel,
}

impl fmt::Debug for AggregateSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AggregateSignature")
            .field("declared_by", &self.declared_by.name())
            .field("element", &self.element)
            .field("result", &self.result)
            .finish()
    }
}

// --- List functions --------------------------------------------------------------

/// An argument the LQP builder supplies when a call leaves out a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Default {
    /// The whole element, the `{*}` struct: group's `by:` key.
    AllFields,
    /// The applied-to list as `value`, the `{value: it}` struct: group's
    /// `into:`.
    ItAsValue,
}

/// Where a parameter's argument is evaluated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scoping {
    /// In the call's own scope: one value per row of the call's context K.
    Value,
    /// A function of an element, which the callee applies to each element of
    /// a list it names, like the struct of a projection over that list.
    Function,
}

/// A parameter, and where its argument is evaluated. A `Function` argument
/// is a struct; its `example` is shown when it is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub name: &'static str,
    pub scoping: Scoping,
    pub example: &'static str,
}

impl Parameter {
    /// A `Value` parameter.
    pub const fn value(name: &'static str) -> Parameter {
        Parameter {
            name,
            scoping: Scoping::Value,
            example: "",
        }
    }

    /// A `Function` parameter, with the example shown when its argument is
    /// not a struct.
    pub const fn function(name: &'static str, example: &'static str) -> Parameter {
        assert!(!example.is_empty(), "a function parameter needs an example");
        Parameter {
            name,
            scoping: Scoping::Function,
            example,
        }
    }
}

/// A parameter passed by name, and the argument a call that leaves it out
/// takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamedParameter {
    pub parameter: Parameter,
    pub default: Default,
}

/// A `Value` argument of a call: its node, and its source span, the
/// argument as the query writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Argument {
    pub node: NodeId,
    pub span: Span,
}

/// A call of a list function, as the function's `build` sees it: the call's
/// span and context K, the type catalog, and its arguments, each built when
/// the function asks for it, in the scoping its parameter declares. A
/// function asks for each argument the call gives exactly once.
pub trait Call {
    fn span(&self) -> Span;

    fn context(&self) -> Cardinality;

    /// The type catalog, whose implicit conversions a function chooses its
    /// signature with.
    fn type_catalog(&self) -> &dyn TypeCatalog;

    /// Whether the call leaves out the argument for `name`, so that it takes
    /// the parameter's default.
    fn uses_default_argument(&self, name: &str) -> bool;

    /// The `Value` argument `name`: its node and where the query writes it.
    fn argument(&mut self, name: &str) -> Result<Argument, NqlError>;

    /// `operand` converted by `conversion`, a cast whose source is `span`; a
    /// function casts an argument whose signature takes it converted.
    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId;

    /// The projection of a `Function` argument applied to each element of
    /// `to`, whose fields are in scope by name; its binder, or `it`, names
    /// the element. Given `it`, a node whose cardinality starts with `to`'s,
    /// the argument binds `it`, or its binder's name, to it instead of the
    /// element, and its elements' fields are in scope by name, as lists when
    /// `it` is longer than `to`; `*` expands them (`group`'s `into:`, applied
    /// to the key).
    fn apply_argument(
        &mut self,
        name: &str,
        to: NodeId,
        it: Option<NodeId>,
    ) -> Result<NodeId, NqlError>;

    /// Shows `node`, which the function built, as coming from `span` of the
    /// query. A node the function built and leaves without a span shows the
    /// call's.
    fn set_span(&mut self, node: NodeId, span: Span);

    /// The span of the field of the `Function` argument `name`, already
    /// applied, that produced its output field `field`.
    fn function_span(&self, name: &str, field: &str) -> Span;

    /// The plan built so far.
    fn plan(&self) -> &Plan;

    /// Adds a node to the plan (`Plan::add`).
    fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId;
}

/// A function that takes its input whole at its enclosing context K. It
/// declares the parameters all its instances share: positional ones, passed
/// by position only, then named ones.
///
/// `build` types a call and builds its node. It asks the call for each
/// argument when it needs it, so it decides the order of its checks.
pub trait ListFunction: Send + Sync {
    fn name(&self) -> &str;

    fn positional_parameters(&self) -> &[Parameter];

    fn named_parameters(&self) -> &[NamedParameter] {
        &[]
    }

    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError>;
}

static AGGREGATE_PARAMETERS: [Parameter; 1] = [Parameter::value("operand")];

/// An aggregate called as a list function: it folds the first axis of its
/// operand past K into one value per row of K, which may be a list
/// (`single`). The aggregates differ only in their kernel (`Aggregate`): the
/// planner and executor handle all of them with the same code.
#[derive(Clone)]
pub struct AggregateFunction(pub Arc<dyn Aggregate>);

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

fn unsupported_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Unsupported, message, span)
}

impl AggregateFunction {
    /// An aggregate's result is at its context K: the cardinality of the
    /// innermost enclosing projection, value projection, filter predicate,
    /// or `group` `by:` or `into:` struct (`()` at top level). Its operand
    /// starts with K, and it folds the first axis of the operand past K. The
    /// function's `signature_for` gives its signature for one element: only
    /// `count` and `single` take elements that are lists, and only `single`
    /// gives a list, whose axes follow K. Where the signature takes the
    /// element converted (`avg` of ints), the operand gets an implicit cast.
    ///
    /// - top level, `count(courses.lectures)`: `(C, L)` -> `()`, counts the courses
    /// - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` -> `(C,)`
    /// - error: `sum(courses.lectures.week)`, each element is a list of weeks
    /// - error: `sum(sum(students.cohort))`, the inner sum is already `()`
    /// - `single(courses.lectures)`: `(C, L)` -> `(L',)`, L' fresh
    pub fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let name = self.0.name();
        // Fold the operand's first axis past the enclosing context.
        let argument = call.argument("operand")?;
        let mut operand = argument.node;
        let operand_type = call.plan().ty(operand).clone();
        let cardinality = call.context();
        if operand_type.cardinality.len() <= cardinality.len() {
            return Err(annotation_error(
                format!(
                    "aggregate '{name}' operand has nothing to fold beneath the enclosing context"
                ),
                call.span(),
            ));
        }

        // An aggregate of an optional list is not supported yet.
        if is_optional_at(&operand_type, cardinality.len()) {
            return Err(unsupported_error(
                format!("aggregate '{name}' of an optional list is not supported yet"),
                call.span(),
            ));
        }

        // The type of one element of the folded list, relative to it.
        let element = relative_field_type(
            &operand_type,
            &operand_type.cardinality[..cardinality.len() + 1],
        );

        // The aggregate's signature for that element folds the operand, cast
        // where the signature takes the element converted.
        let signature = match self.0.clone().signature_for(&element, call.type_catalog()) {
            Ok(signature) => signature,
            Err(message) => return Err(annotation_error(message, call.span())),
        };
        if signature.element.element != element.element {
            let conversion = call
                .type_catalog()
                .implicit_conversion(&element.element, &signature.element.element)
                .unwrap_or_else(|| {
                    panic!(
                        "no implicit conversion from {element:?} to {:?}",
                        signature.element
                    )
                });
            operand = call.cast(operand, &conversion, argument.span);
        }

        // The result's first lists leave the rows of the folded list they
        // were in, so they get fresh alignments
        // (docs/implementation/alignments.md); a result that is a list keeps
        // its axes after K.
        let output_per_row = with_fresh_first_lists(&signature.result, Minted::Picked);
        let mut output_cardinality = cardinality;
        output_cardinality.extend(output_per_row.cardinality.iter().cloned());
        let output_type = NqlType::new(
            output_per_row.element,
            output_cardinality,
            output_per_row.optional,
        );
        Ok(call.add(NodeKind::Aggregate { signature, operand }, output_type))
    }
}

impl ListFunction for AggregateFunction {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn positional_parameters(&self) -> &[Parameter] {
        &AGGREGATE_PARAMETERS
    }

    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        AggregateFunction::build(self, call)
    }
}

// --- The catalog ------------------------------------------------------------------

/// The functions and operators a query may use. Calls are looked up by name,
/// operators by symbol, separately for binary and unary operators (`-` is
/// both), so a function name never collides with an operator.
#[derive(Clone, Default)]
pub struct FunctionCatalog {
    pub functions: HashMap<String, Arc<dyn ListFunction>>,
    pub binary: HashMap<String, Arc<BinaryOp>>,
    pub unary: HashMap<String, Arc<UnaryOp>>,
}

impl FunctionCatalog {
    pub fn new() -> FunctionCatalog {
        FunctionCatalog::default()
    }

    /// The function called `name`, or None: a query may name any function.
    pub fn function(&self, name: &str) -> Option<Arc<dyn ListFunction>> {
        self.functions.get(name).cloned()
    }

    /// The operator for `symbol`, which the grammar guarantees exists.
    pub fn binary_operator(&self, symbol: &str) -> Arc<BinaryOp> {
        self.binary
            .get(symbol)
            .unwrap_or_else(|| panic!("no binary operator {symbol:?}"))
            .clone()
    }

    /// The operator for `symbol`, which the grammar guarantees exists.
    pub fn unary_operator(&self, symbol: &str) -> Arc<UnaryOp> {
        self.unary
            .get(symbol)
            .unwrap_or_else(|| panic!("no unary operator {symbol:?}"))
            .clone()
    }
}
