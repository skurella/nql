//! Functions and their signatures: the choice of a signature for a call,
//! scalar functions (operators among them), aggregates, how a call is typed
//! and builds its node, and the function catalog.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::syntax::span::Span;
use crate::types::alignment::Minted;
use crate::types::cardinality::Cardinality;
use crate::types::nql_type::{ElementKind, Kind, NqlType, PrimitiveType};
use crate::types::value::Value;

// --- Signatures --------------------------------------------------------------

/// How a call gives a parameter its argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassedBy {
    /// By its place among the call's arguments.
    Position,
    /// By its name, `by: {status}`.
    Name,
}

/// The argument a call that leaves out a parameter takes: the LQP builder
/// applies `AllFields`, and `group` lowers `ItAsValue` itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultArgument {
    /// The whole element, the `{*}` struct: group's `by:` key.
    AllFields,
    /// The applied-to list as `value`, the `{value: it}` struct: group's
    /// `into:`.
    ItAsValue,
}

/// A parameter of a function: its name, its type, how a call passes it and,
/// for a parameter passed by name, the argument a call that leaves it out
/// takes. `example` is an argument that would do, which an error about an
/// invalid argument shows. A signature's parameter has the element type it
/// takes; the parameters a call binds have no type, `()`.
///
/// Its rules are checked where it is declared, by [`check_signatures`] and
/// [`check_list_function_parameters`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter<T> {
    pub name: &'static str,
    pub param_type: T,
    pub passed_by: PassedBy,
    pub default: Option<DefaultArgument>,
    pub example: Option<&'static str>,
}

impl<T> Parameter<T> {
    /// A parameter passed by position, of the type `param_type`.
    pub fn positional(name: &'static str, param_type: T) -> Parameter<T> {
        Parameter {
            name,
            param_type,
            passed_by: PassedBy::Position,
            default: None,
            example: None,
        }
    }
}

impl Parameter<()> {
    /// A parameter passed by name, which takes `default` when a call leaves
    /// it out.
    pub fn named(
        name: &'static str,
        default: DefaultArgument,
        example: &'static str,
    ) -> Parameter<()> {
        Parameter {
            name,
            param_type: (),
            passed_by: PassedBy::Name,
            default: Some(default),
            example: Some(example),
        }
    }
}

/// One list of parameters a call binds.
pub type ParameterList = Vec<Parameter<()>>;

/// An operator or aggregate declared for one list of parameter element types:
/// the element type of each parameter (for an aggregate, of one element of the
/// list it folds), the result's element type, and the implementation. Whether
/// the result is optional is decided as for any call of it: an operand that is
/// null, `min` of an empty list.
#[derive(Clone, Debug)]
pub struct Signature<K> {
    pub parameters: Vec<Parameter<PrimitiveType>>,
    pub result: PrimitiveType,
    pub kernel: K,
}

impl<K> Signature<K> {
    /// The element type of each parameter.
    pub fn parameter_types(&self) -> Vec<&PrimitiveType> {
        self.parameters.iter().map(|p| &p.param_type).collect()
    }
}

/// The names of `parameters` are unique.
fn check_unique_names<T>(parameters: &[Parameter<T>]) {
    let names: Vec<&str> = parameters.iter().map(|p| p.name).collect();
    let unique: HashSet<&str> = names.iter().copied().collect();
    assert!(
        unique.len() == names.len(),
        "parameter names {names:?} repeat a name"
    );
}

/// There is a signature, each has at least `minimum` parameters, and at most
/// `maximum` where there is one, its parameters are passed by position, without
/// a default, under unique names, no two have the same parameter types, and
/// those with as many parameters name them alike, so a call binds the same
/// parameters whichever of them it ends up with.
pub fn check_signatures<K>(
    owner: &str,
    signatures: &[Signature<K>],
    minimum: usize,
    maximum: Option<usize>,
) {
    assert!(!signatures.is_empty(), "{owner}: no signature");
    let mut declared = HashSet::new();
    let mut names_by_count: HashMap<usize, Vec<&str>> = HashMap::new();
    for signature in signatures {
        let types = signature.parameter_types();
        let count = types.len();

        // The parameters themselves.
        check_unique_names(&signature.parameters);
        for parameter in &signature.parameters {
            assert!(
                parameter.passed_by == PassedBy::Position,
                "signature parameter '{}' is not passed by position",
                parameter.name
            );
            assert!(
                parameter.default.is_none(),
                "parameter '{}' is positional and has a default",
                parameter.name
            );
        }

        // How many there are.
        assert!(
            count >= minimum,
            "{owner}: signature {types:?} takes {count} parameter(s), fewer than {minimum}"
        );
        if let Some(maximum) = maximum {
            assert!(
                count <= maximum,
                "{owner}: signature {types:?} takes {count} parameter(s), more than {maximum}"
            );
        }

        // Against the other signatures.
        assert!(
            declared.insert(types),
            "{owner}: a signature is declared twice"
        );
        let names: Vec<&str> = signature.parameters.iter().map(|p| p.name).collect();
        let first = names_by_count.entry(count).or_insert_with(|| names.clone());
        assert!(
            *first == names,
            "{owner}: signatures with {count} parameter(s) name them differently"
        );
    }
}

/// The number of `parameters` a call passes by position.
pub fn positional_parameter_count<T>(parameters: &[Parameter<T>]) -> usize {
    let positional = parameters.iter();
    positional
        .filter(|parameter| parameter.passed_by == PassedBy::Position)
        .count()
}

/// A list function's parameters have unique names, those passed by position
/// come before those passed by name and have no default, and each passed by
/// name has one, which a call that leaves it out takes.
pub fn check_list_function_parameters<T>(parameters: &[Parameter<T>]) {
    check_unique_names(parameters);
    let mut named_seen = false;
    for parameter in parameters {
        match parameter.passed_by {
            PassedBy::Position => {
                assert!(
                    !named_seen,
                    "parameter '{}' is passed by position after one passed by name",
                    parameter.name
                );
                assert!(
                    parameter.default.is_none(),
                    "parameter '{}' is positional and has a default",
                    parameter.name
                );
            }
            PassedBy::Name => {
                named_seen = true;
                assert!(
                    parameter.default.is_some(),
                    "parameter '{}' is passed by name and has no default",
                    parameter.name
                );
            }
        }
    }
}

/// The signature chosen for a call, by its index among those offered, and per
/// argument the conversion declared implicit that it needs, or None where the
/// argument's element is the parameter's type.
#[derive(Clone, Debug)]
pub struct SignatureChoice {
    pub index: usize,
    pub conversions: Vec<Option<Conversion>>,
}

impl SignatureChoice {
    /// The choice of the signature `index`, which has `parameters`.
    pub fn new(
        parameters: &[Parameter<PrimitiveType>],
        index: usize,
        conversions: Vec<Option<Conversion>>,
    ) -> SignatureChoice {
        assert!(
            conversions.len() == parameters.len(),
            "{} conversions for parameters {:?}",
            conversions.len(),
            parameters.iter().map(|p| p.name).collect::<Vec<_>>()
        );
        for (conversion, parameter) in conversions.iter().zip(parameters) {
            let Some(conversion) = conversion else {
                continue;
            };
            assert!(
                conversion.implicit,
                "an implicit cast of a conversion not declared implicit"
            );
            assert!(
                conversion.target == parameter.param_type,
                "a conversion to {} for a parameter {}",
                conversion.target.name(),
                parameter.param_type.name()
            );
        }
        SignatureChoice { index, conversions }
    }

    fn conversion_count(&self) -> usize {
        self.conversions.iter().flatten().count()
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

/// The signature for a call whose arguments have these element types, among
/// those with as many parameters as there are arguments (`-` has signatures
/// of one and of two), of which there is at least one. A signature fits when
/// each argument is its parameter's type or converts to it by one conversion
/// declared implicit; chains are not followed. Of those that fit, the one
/// needing the fewest conversions in total is chosen, so an exact match wins;
/// several with the fewest are a tie.
pub fn choose_signature<K>(
    signatures: &[Signature<K>],
    arguments: &[ElementKind<'_>],
    type_catalog: &dyn TypeCatalog,
) -> Result<SignatureChoice, NoSignature> {
    let count = arguments.len();
    let mut candidates = signatures
        .iter()
        .enumerate()
        .filter(|(_, signature)| signature.parameters.len() == count)
        .peekable();
    assert!(
        candidates.peek().is_some(),
        "no signature takes {count} argument(s)"
    );

    // The candidates that fit, each with the conversions it needs.
    let mut fits: Vec<SignatureChoice> = Vec::new();
    for (index, signature) in candidates {
        let mut conversions = Vec::new();
        for (argument, parameter) in arguments.iter().zip(&signature.parameters) {
            let target = ElementKind::Primitive(&parameter.param_type);
            if *argument == target {
                conversions.push(None);
            } else if let Some(conversion) = type_catalog.implicit_conversion(*argument, target) {
                conversions.push(Some(conversion));
            } else {
                break;
            }
        }
        if conversions.len() == count {
            fits.push(SignatureChoice::new(
                &signature.parameters,
                index,
                conversions,
            ));
        }
    }

    // The one with the fewest conversions.
    let Some(fewest) = fits.iter().map(SignatureChoice::conversion_count).min() else {
        return Err(NoSignature::NoneFits);
    };
    fits.retain(|choice| choice.conversion_count() == fewest);
    if fits.len() > 1 {
        return Err(NoSignature::Tie);
    }
    Ok(fits.remove(0))
}

// --- Scalar functions and aggregates -----------------------------------------

/// A scalar function's implementation: one element per operand, never a list,
/// borrowed so that no row is cloned. An `Err` gives an error value.
pub type ScalarKernel = fn(&[&Value]) -> Result<Value, String>;

/// An aggregate's implementation: folds the elements of a list. An `Err` gives
/// an error value.
pub type AggregateKernel = fn(&[Value]) -> Result<Value, String>;

/// A scalar function, as a node holds it: declared by the signatures of the
/// element types it applies to, each with one or more parameters (`-` has
/// signatures with one and with two). The result cardinality is decided by the
/// LQP builder. The implementation takes one element per operand, never a
/// list: the executor applies it pointwise. `takes_null_and_error_elements`
/// says whether it gets elements that are null or error values and decides
/// itself what they mean, as `and` and `or` do (`null or true` is `true`);
/// otherwise an element that is an error value gives that error, and else a
/// null element gives null.
#[derive(Debug)]
pub struct ScalarOp {
    pub name: String,
    pub signatures: Vec<Signature<ScalarKernel>>,
    pub takes_null_and_error_elements: bool,
}

impl ScalarOp {
    pub fn new(
        name: &str,
        signatures: Vec<Signature<ScalarKernel>>,
        takes_null_and_error_elements: bool,
    ) -> ScalarOp {
        check_signatures(name, &signatures, 1, None);
        ScalarOp {
            name: name.to_string(),
            signatures,
            takes_null_and_error_elements,
        }
    }
}

/// What a node holds of a scalar function's signature: the function, and which
/// of its signatures.
#[derive(Clone, Debug)]
pub struct ScalarSignature {
    op: Arc<ScalarOp>,
    index: usize,
}

impl ScalarSignature {
    pub fn new(op: Arc<ScalarOp>, index: usize) -> ScalarSignature {
        assert!(
            index < op.signatures.len(),
            "signature {index} is not one of {}'s",
            op.name
        );
        ScalarSignature { op, index }
    }

    /// The function.
    pub fn op(&self) -> &Arc<ScalarOp> {
        &self.op
    }

    /// Which of the function's signatures.
    pub fn index(&self) -> usize {
        self.index
    }

    /// The signature chosen.
    pub fn signature(&self) -> &Signature<ScalarKernel> {
        &self.op.signatures[self.index]
    }

    /// The function's name.
    pub fn name(&self) -> &str {
        &self.op.name
    }
}

/// An aggregate: it folds a list to one value, through the implementation of
/// its signature for the list's elements (`signature_for`).
pub trait Aggregate: Send + Sync {
    fn name(&self) -> &str;

    /// Whether the implementation gets elements that are error values and
    /// decides itself what they mean, as `count`, `any` and `all` do;
    /// otherwise an error element makes the aggregate that error.
    fn takes_error_elements(&self) -> bool;

    /// The aggregate's signature for `element`, the type of one element of the
    /// folded list, or a message saying why there is none. The signature's
    /// `element` is the one it takes: `element` itself, or, where `element`
    /// must be converted first by a conversion `type_catalog` declares
    /// implicit (`avg` of ints), the type it is converted to.
    fn signature_for(
        self: Arc<Self>,
        element: &NqlType,
        type_catalog: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String>;
}

/// An aggregate's signature for one type of element, which
/// [`Aggregate::signature_for`] gives and an aggregate node holds: the
/// aggregate that declares it, the type of one element it folds (after an
/// implicit cast where there is one), the type of the result, one per row of
/// the enclosing context, and the implementation. Unlike a [`Signature`] it
/// holds whole types: the element may be a list, a struct or optional
/// (`count`), and the result says whether it is optional (`min` of an empty
/// list).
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

// --- Functions and their calls -----------------------------------------------

/// An argument of a call built in the call's scope ([`Call::argument`]): its
/// node, and its source span, the argument as the query writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Argument {
    pub node: NodeId,
    pub span: Span,
}

/// A call of a function, as the function's `build` sees it: the call's span
/// and context K, the type catalog, the plan, and its arguments, each built
/// when the function asks for it. A function asks for each argument the call
/// gives exactly once.
pub trait Call {
    fn span(&self) -> Span;

    fn context(&self) -> Cardinality;

    /// The type catalog, whose implicit conversions a function chooses its
    /// signature with.
    fn type_catalog(&self) -> &dyn TypeCatalog;

    /// The names of the parameters the call binds: those of the function's
    /// `signatures_parameters` with as many passed by position as the call
    /// gives, which agree on them.
    fn parameter_names(&self) -> Vec<&'static str>;

    /// Whether the call leaves out the argument for `name`, so that it takes
    /// the parameter's default.
    fn uses_default_argument(&self, name: &str) -> bool;

    /// The argument the call gives for parameter `name`, built in the call's
    /// scope.
    fn argument(&mut self, name: &str) -> Result<Argument, NqlError>;

    /// `producer` lifted to `donor` when it is shorter: it is one value per row
    /// of the context, so it is zipped with all its axes; the lift's source is
    /// `span`. Otherwise `producer` itself.
    fn lift(&mut self, producer: NodeId, donor: NodeId, span: Span) -> NodeId;

    /// `operand` converted by `conversion`, a cast whose source is `span`; a
    /// function casts an argument whose signature takes it converted.
    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId;

    /// The struct the call gives for parameter `name`, built once per element
    /// of `to`, whose fields are in scope by name; its binder, or `it`, names
    /// the element. Its cardinality is `to`'s: every field is lifted to `to`,
    /// so `by: {a: 42}` gives one `{a: 42}` per element of `to`, and `by: {}`
    /// one `{}`. Given `it`, a node whose cardinality starts with `to`'s, the
    /// argument binds `it`, or its binder's name, to it instead of the element,
    /// and its elements' fields are in scope by name, as lists when `it` is
    /// longer than `to`; `*` expands them (`group`'s `into:`, applied to the
    /// key). An argument that is not a struct is an error that shows the
    /// parameter's `example`. When the call leaves the argument out, the
    /// function applies its default, `{*}`; `group` handles a left-out `into:`
    /// itself.
    fn apply_argument(
        &mut self,
        name: &str,
        to: NodeId,
        it: Option<NodeId>,
    ) -> Result<NodeId, NqlError>;

    /// Shows `node`, which the function built, as coming from `span` of the
    /// query. A function gives a span to each node it builds other than its
    /// result, which shows the call's.
    fn set_span(&mut self, node: NodeId, span: Span);

    /// The span of the field of the argument `name`, already applied to each
    /// element of a list, that produced its output field `field`.
    fn function_span(&self, name: &str, field: &str) -> Span;

    /// The plan built so far.
    fn plan(&self) -> &Plan;

    /// Adds a node to the plan ([`Plan::add`]).
    fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId;
}

/// A function a query calls, by its name or, for an operator, by its symbol or
/// keyword (`+`, `and`). Each implementation is one way the planner and
/// executor handle a function.
///
/// `build` types a call and builds its node. It asks the call for each argument
/// when it needs it, so it decides the order of its checks, and whether it asks
/// for an argument built in the call's scope ([`Call::argument`]) or one applied
/// to each element of a list ([`Call::apply_argument`]).
pub trait Function: Send + Sync {
    fn name(&self) -> &str;

    /// The parameter lists a call binds one of: a scalar function's are its
    /// signatures' parameters, and a list function has one list. Lists with as
    /// many parameters passed by position name them alike.
    fn signatures_parameters(&self) -> &[ParameterList];

    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError>;

    /// The scalar function this is, if it is one: an operator has to be.
    fn as_scalar(&self) -> Option<&Arc<ScalarOp>> {
        None
    }
}

/// A function applied pointwise to single values, at most one of its arguments
/// a list in each row of the context K, lifted as an operator's operand is
/// (docs/language/operators.md). The operators other than `??` are scalar
/// functions. Its arguments are positional, as many as one of its signatures
/// has parameters.
pub struct ScalarFunction {
    op: Arc<ScalarOp>,
    parameters: Vec<ParameterList>,
}

impl ScalarFunction {
    pub fn new(op: Arc<ScalarOp>) -> ScalarFunction {
        let untyped = |signature: &Signature<ScalarKernel>| {
            let parameters = signature.parameters.iter();
            parameters
                .map(|p| Parameter::positional(p.name, ()))
                .collect()
        };
        let parameters = op.signatures.iter().map(untyped).collect();
        ScalarFunction { op, parameters }
    }
}

impl Function for ScalarFunction {
    fn name(&self) -> &str {
        &self.op.name
    }

    fn signatures_parameters(&self) -> &[ParameterList] {
        &self.parameters
    }

    fn as_scalar(&self) -> Option<&Arc<ScalarOp>> {
        Some(&self.op)
    }

    /// Chooses the signature by the arguments' element types and builds a
    /// function node.
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let mut arguments = Vec::new();
        for name in call.parameter_names() {
            arguments.push(call.argument(name)?);
        }
        // Typed in another frame: a query nests operators as deep as the
        // parser allows, and each level holds this one.
        apply_scalar(&self.op, call, arguments)
    }
}

/// The node of the scalar function `op` applied to `arguments`.
fn apply_scalar(
    op: &Arc<ScalarOp>,
    call: &mut dyn Call,
    arguments: Vec<Argument>,
) -> Result<NodeId, NqlError> {
    // The signature for the arguments' element types.
    let types = if arguments.len() == 1 {
        "this type"
    } else {
        "these types"
    };
    let what = format!("function '{}'", op.name);
    let kinds: Vec<ElementKind<'_>> = arguments
        .iter()
        .map(|argument| call.plan().output_type(argument.node).element_kind())
        .collect();
    let choice = match choose_signature(&op.signatures, &kinds, call.type_catalog()) {
        Ok(choice) => choice,
        Err(NoSignature::NoneFits) => {
            let message = format!("{what} not supported for {types}");
            return Err(annotation_error(message, call.span()));
        }
        Err(NoSignature::Tie) => {
            let message = format!(
                "{what} is ambiguous for {types}: \
                     several signatures need the same number of conversions"
            );
            return Err(annotation_error(message, call.span()));
        }
    };

    // Each argument the signature converts is cast first, so one that is
    // lifted below is converted once per row of the context.
    let converted: Vec<NodeId> = arguments
        .iter()
        .zip(&choice.conversions)
        .map(|(argument, conversion)| match conversion {
            Some(conversion) => call.cast(argument.node, conversion, argument.span),
            None => argument.node,
        })
        .collect();

    // Every argument starts with the context K; those longer than K are
    // lists.
    let context = call.context();
    for &argument in &converted {
        let cardinality = call.plan().output_type(argument).cardinality();
        assert!(
            cardinality.starts_with(&context),
            "an argument at {cardinality:?} does not start with the context {context:?}"
        );
    }
    let depth_of = |id: &NodeId| call.plan().output_type(*id).depth();
    let list_arguments: Vec<NodeId> = converted
        .iter()
        .copied()
        .filter(|id| depth_of(id) > context.len())
        .collect();

    // The other arguments are one value per row of K: pair each with the
    // rows of the list argument. With no list argument nothing is lifted.
    let (lifted, cardinality) = match list_arguments[..] {
        [] => (converted, context),
        [donor] => {
            let lifted = converted
                .into_iter()
                .zip(&arguments)
                .map(|(argument, original)| call.lift(argument, donor, original.span))
                .collect();
            (lifted, call.plan().output_type(donor).cardinality())
        }
        // Which elements of two lists pair is not decided by their
        // cardinalities.
        _ => {
            let message = format!(
                "{what} cannot be applied between two lists; \
                     write it inside a value projection, e.g. items.(count * price)"
            );
            return Err(annotation_error(message, call.span()));
        }
    };

    // A null argument gives null. The lifted arguments share their axes, so
    // only the element can differ.
    let element_optional = |id: &NodeId| call.plan().output_type(*id).element().optional;
    let element = NqlType {
        kind: Kind::Primitive(op.signatures[choice.index].result.clone()),
        optional: lifted.iter().any(element_optional),
    };
    let kind = NodeKind::Function {
        signature: ScalarSignature::new(op.clone(), choice.index),
        arguments: lifted,
    };
    Ok(call.add(kind, element.wrap(&cardinality)))
}

/// An aggregate called as a list function: it folds the first axis of its
/// operand past K into one value per row of K, which may be a list
/// (`single`). The aggregates differ only in their [`Aggregate`]: the planner
/// and executor handle all of them with the same code.
pub struct AggregateFunction {
    aggregate: Arc<dyn Aggregate>,
    parameters: [ParameterList; 1],
}

impl AggregateFunction {
    pub fn new(aggregate: Arc<dyn Aggregate>) -> AggregateFunction {
        let parameters = [vec![Parameter::positional("operand", ())]];
        check_list_function_parameters(&parameters[0]);
        AggregateFunction {
            aggregate,
            parameters,
        }
    }
}

impl Function for AggregateFunction {
    fn name(&self) -> &str {
        self.aggregate.name()
    }

    fn signatures_parameters(&self) -> &[ParameterList] {
        &self.parameters
    }

    /// An aggregate's result is at its context K: the cardinality of the
    /// innermost enclosing projection, value projection, filter predicate, or
    /// `group` `by:` or `into:` struct (`()` at top level). Its operand starts
    /// with K, and it folds the first axis of the operand past K. The
    /// aggregate's `signature_for` gives its signature for one element: only
    /// `count` and `single` take elements that are lists, and only `single`
    /// gives a list, whose axes follow K. Where the signature takes the element
    /// converted (`avg` of ints), the operand gets an implicit cast.
    ///
    /// - top level, `count(courses.lectures)`: `(C, L)` → `()`, counts the courses
    /// - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
    /// - error: `sum(courses.lectures.week)`, each element is a list of weeks
    /// - error: `sum(sum(students.cohort))`, the inner sum is already `()`
    /// - `single(courses.lectures)`: `(C, L)` → `(L',)`, L' fresh
    fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        // Fold the operand's first axis past the enclosing context.
        let argument = call.argument("operand")?;
        apply_aggregate(&self.aggregate, call, argument)
    }
}

/// The node of `aggregate` folding `argument`.
fn apply_aggregate(
    aggregate: &Arc<dyn Aggregate>,
    call: &mut dyn Call,
    argument: Argument,
) -> Result<NodeId, NqlError> {
    let name = aggregate.name();
    let mut operand = argument.node;
    let operand_type = call.plan().output_type(operand).clone();
    let context = call.context();
    if operand_type.depth() <= context.len() {
        let message =
            format!("aggregate '{name}' operand has nothing to fold beneath the enclosing context");
        return Err(annotation_error(message, call.span()));
    }

    // The type of one element of the folded list.
    let element = operand_type.strip(context.len() + 1);

    // The aggregate's signature for that element folds the operand, cast
    // where the signature takes the element converted.
    let signature = match aggregate
        .clone()
        .signature_for(element, call.type_catalog())
    {
        Ok(signature) => signature,
        Err(message) => return Err(annotation_error(message, call.span())),
    };
    if signature.element.element_kind() != element.element_kind() {
        let conversion = call
            .type_catalog()
            .implicit_conversion(element.element_kind(), signature.element.element_kind());
        let Some(conversion) = conversion else {
            panic!(
                "no implicit conversion from {element:?} to {:?}",
                signature.element
            );
        };
        operand = call.cast(operand, &conversion, argument.span);
    }

    // The result's first lists leave the rows of the folded list they were
    // in, so they get fresh alignments (docs/implementation/alignments.md);
    // a result that is a list keeps its axes after K.
    let mut output_per_row = signature.result.with_fresh_first_lists(Minted::Picked);
    // Of an optional list, the result is null where the list is.
    if operand_type.is_optional_at(context.len()) {
        output_per_row.optional = true;
    }
    let output_type = output_per_row.wrap(&context);
    Ok(call.add(NodeKind::Aggregate { signature, operand }, output_type))
}

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

// --- The catalog -------------------------------------------------------------

/// The functions a query may call: by name, or, for an operator, by its symbol
/// or keyword (`+`, `and`). One table holds both: `-` is one scalar function,
/// whose signatures have one parameter (negation) or two (subtraction).
#[derive(Clone, Default)]
pub struct FunctionCatalog {
    pub functions: HashMap<String, Arc<dyn Function>>,
}

impl FunctionCatalog {
    pub fn new(functions: HashMap<String, Arc<dyn Function>>) -> FunctionCatalog {
        FunctionCatalog { functions }
    }

    /// The function called `name`, or None: a query may name any function, and
    /// a catalog need not declare every operator.
    pub fn function(&self, name: &str) -> Option<Arc<dyn Function>> {
        self.functions.get(name).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::format::format_lqp;
    use crate::plan::test_support::{
        CALL_SPAN, MockCall, TestAggregate, TestTypes, add_scan, axis, bool_type, float_type,
        int_type, lists, literal, minus, optional, optional_axis, plus, prim, scalar_op, signature,
        struct_of, text_type,
    };
    use crate::types::type_text::TypeFormatter;

    fn signatures(rows: &[(&[&str], &str)]) -> Vec<Signature<ScalarKernel>> {
        rows.iter()
            .map(|(parameters, result)| signature(parameters, result))
            .collect()
    }

    fn choose(
        offered: &[Signature<ScalarKernel>],
        arguments: &[NqlType],
    ) -> Result<SignatureChoice, NoSignature> {
        let kinds: Vec<ElementKind<'_>> = arguments.iter().map(NqlType::element_kind).collect();
        choose_signature(offered, &kinds, &TestTypes::new())
    }

    // --- Signatures ----------------------------------------------------------

    #[test]
    fn an_exact_match_wins_over_a_conversion() {
        let offered = signatures(&[(&["float", "float"], "bool"), (&["int", "int"], "bool")]);

        let choice = choose(&offered, &[int_type(), int_type()]).unwrap();

        assert_eq!(choice.index, 1);
        assert!(choice.conversions.iter().all(Option::is_none));
    }

    #[test]
    fn an_argument_converts_by_one_implicit_conversion() {
        let offered = signatures(&[(&["text", "text"], "bool"), (&["float", "float"], "bool")]);

        let choice = choose(&offered, &[int_type(), float_type()]).unwrap();

        assert_eq!(choice.index, 1);
        let conversion = choice.conversions[0].as_ref().unwrap();
        assert_eq!(conversion.source, prim("int"));
        assert_eq!(conversion.target, prim("float"));
        assert!(choice.conversions[1].is_none());
    }

    #[test]
    fn only_signatures_with_as_many_parameters_are_candidates() {
        let offered = minus();

        let negation = choose(&offered.signatures, &[int_type()]).unwrap();
        let subtraction = choose(&offered.signatures, &[int_type(), int_type()]).unwrap();

        assert_eq!((negation.index, subtraction.index), (0, 1));
    }

    #[test]
    #[should_panic(expected = "no signature takes 3 argument(s)")]
    fn a_call_has_as_many_arguments_as_a_signature() {
        let _ = choose(&minus().signatures, &[int_type(), int_type(), int_type()]);
    }

    #[test]
    fn signatures_tie_or_none_fits() {
        // `int, int` needs one conversion for either signature.
        let tied = signatures(&[(&["int", "float"], "bool"), (&["float", "int"], "bool")]);
        let ints = signatures(&[(&["int", "int"], "bool")]);
        let empty = struct_of(&[]);

        let tie = choose(&tied, &[int_type(), int_type()]);
        // `float` does not convert to `int`, and a struct to nothing.
        let floats = choose(&ints, &[float_type(), int_type()]);
        let structs = choose(&ints, &[empty.clone(), empty]);

        assert_eq!(tie.unwrap_err(), NoSignature::Tie);
        assert_eq!(floats.unwrap_err(), NoSignature::NoneFits);
        assert_eq!(structs.unwrap_err(), NoSignature::NoneFits);
    }

    #[test]
    fn a_choice_holds_implicit_conversions_to_the_parameters() {
        let parameters = signature(&["float"], "float").parameters;
        let conversion = TestTypes::new().conversion(&prim("int"), &prim("float"));

        let choice = SignatureChoice::new(&parameters, 0, vec![conversion]);

        assert_eq!(choice.conversions.len(), 1);
    }

    #[test]
    #[should_panic(expected = "0 conversions for parameters")]
    fn a_choice_has_a_conversion_or_none_per_parameter() {
        SignatureChoice::new(&signature(&["int"], "int").parameters, 0, vec![]);
    }

    #[test]
    #[should_panic(expected = "a conversion not declared implicit")]
    fn a_choice_holds_no_explicit_conversion() {
        let explicit = Conversion::new(prim("int"), prim("float"), false, |v| Ok(v.clone()));

        SignatureChoice::new(
            &signature(&["float"], "float").parameters,
            0,
            vec![Some(explicit)],
        );
    }

    #[test]
    #[should_panic(expected = "a conversion to float for a parameter int")]
    fn a_choice_converts_to_the_parameters_type() {
        let conversion = TestTypes::new().conversion(&prim("int"), &prim("float"));

        SignatureChoice::new(&signature(&["int"], "int").parameters, 0, vec![conversion]);
    }

    #[test]
    fn signatures_within_their_bounds_are_accepted() {
        let offered = signatures(&[(&["int"], "int"), (&["int", "int"], "int")]);

        check_signatures("-", &offered, 1, Some(2));
        check_signatures("-", &offered, 1, None);
    }

    type Offered = Vec<Signature<ScalarKernel>>;

    /// The message with which `check_signatures` rejects `offered`.
    fn rejected(offered: Vec<Signature<ScalarKernel>>, maximum: Option<usize>) -> String {
        let checked = std::panic::catch_unwind(|| check_signatures("f", &offered, 2, maximum));
        let panic = checked.expect_err("the signatures are rejected");
        match panic.downcast::<String>() {
            Ok(message) => *message,
            Err(panic) => panic.downcast::<&str>().expect("a message").to_string(),
        }
    }

    #[test]
    fn each_rule_of_signatures_is_checked() {
        let pair = || signature(&["int", "int"], "int");
        let edited = |edit: fn(&mut Parameter<PrimitiveType>)| {
            let mut edited = pair();
            edit(&mut edited.parameters[1]);
            edited
        };
        let renamed = |name: &'static str| {
            let mut renamed = signature(&["float", "float"], "float");
            renamed.parameters[1].name = name;
            renamed
        };
        let cases: Vec<(Offered, Option<usize>, &str)> = vec![
            (vec![], None, "f: no signature"),
            (vec![edited(|p| p.name = "left")], None, "repeat a name"),
            (
                vec![edited(|p| p.passed_by = PassedBy::Name)],
                None,
                "'right' is not passed by position",
            ),
            (
                vec![edited(|p| p.default = Some(DefaultArgument::AllFields))],
                None,
                "'right' is positional and has a default",
            ),
            (vec![signature(&["int"], "int")], None, "fewer than 2"),
            (vec![pair()], Some(1), "more than 1"),
            (vec![pair(), pair()], None, "a signature is declared twice"),
            (
                vec![pair(), renamed("other")],
                None,
                "name them differently",
            ),
        ];

        for (offered, maximum, expected) in cases {
            let message = rejected(offered, maximum);

            assert!(message.contains(expected), "{message}\nnot: {expected}");
        }
    }

    #[test]
    fn a_list_functions_positional_parameters_come_first() {
        check_list_function_parameters(&[
            Parameter::positional("input", ()),
            Parameter::named("by", DefaultArgument::AllFields, "{status}"),
            Parameter::named("into", DefaultArgument::ItAsValue, "{n: count(it)}"),
        ]);
        check_list_function_parameters::<()>(&[]);
    }

    #[test]
    #[should_panic(expected = "'input' is passed by position after one passed by name")]
    fn a_positional_parameter_after_a_named_one_is_rejected() {
        check_list_function_parameters(&[
            Parameter::named("by", DefaultArgument::AllFields, "{status}"),
            Parameter::positional("input", ()),
        ]);
    }

    #[test]
    #[should_panic(expected = "repeat a name")]
    fn a_list_functions_parameters_have_unique_names() {
        check_list_function_parameters(&[
            Parameter::positional("input", ()),
            Parameter::positional("input", ()),
        ]);
    }

    #[test]
    #[should_panic(expected = "'by' is passed by name and has no default")]
    fn a_named_parameter_has_a_default() {
        let mut by = Parameter::named("by", DefaultArgument::AllFields, "{status}");
        by.default = None;

        check_list_function_parameters(&[by]);
    }

    #[test]
    #[should_panic(expected = "'input' is positional and has a default")]
    fn a_positional_parameter_has_no_default() {
        let mut input = Parameter::positional("input", ());
        input.default = Some(DefaultArgument::AllFields);

        check_list_function_parameters(&[input]);
    }

    #[test]
    #[should_panic(expected = "signature 2 is not one of +'s")]
    fn a_scalar_signature_is_one_of_its_functions() {
        let second = ScalarSignature::new(plus(), 1);
        assert_eq!((second.name(), second.index()), ("+", 1));
        assert_eq!(second.op().name, "+");

        ScalarSignature::new(plus(), 2);
    }

    #[test]
    fn a_catalog_looks_functions_up_by_name() {
        let minus: Arc<dyn Function> = Arc::new(ScalarFunction::new(minus()));
        let count: Arc<dyn Function> =
            Arc::new(AggregateFunction::new(Arc::new(TestAggregate::Count)));
        let catalog = FunctionCatalog::new(HashMap::from([
            ("-".to_string(), minus),
            ("count".to_string(), count),
        ]));

        let found = catalog.function("-").expect("declared");

        assert_eq!(found.as_scalar().map(|op| op.name.as_str()), Some("-"));
        let count = catalog.function("count").expect("declared");
        assert!(count.as_scalar().is_none());
        assert!(catalog.function("nope").is_none());
    }

    #[test]
    fn functions_declare_the_parameter_lists_a_call_binds() {
        let minus = ScalarFunction::new(minus());
        let count = AggregateFunction::new(Arc::new(TestAggregate::Count));
        let names = |function: &dyn Function| -> Vec<Vec<&str>> {
            let lists = function.signatures_parameters().iter();
            lists
                .map(|list| list.iter().map(|p| p.name).collect())
                .collect()
        };

        assert_eq!(minus.name(), "-");
        assert_eq!(count.name(), "count");
        assert_eq!(
            names(&minus),
            [
                vec!["operand"],
                vec!["left", "right"],
                vec!["left", "right"]
            ]
        );
        assert_eq!(names(&count), [["operand"]]);
    }

    // --- ScalarFunction::build -----------------------------------------------

    fn written(call: &MockCall, root: NodeId) -> String {
        format_lqp(&call.plan, root, &mut TypeFormatter::default())
    }

    fn sum() -> ScalarFunction {
        ScalarFunction::new(plus())
    }

    fn assert_annotation(built: Result<NodeId, NqlError>, message: &str) {
        let error = built.expect_err("the call is rejected");

        assert_eq!(error.kind, ErrorKind::Annotation);
        assert_eq!(error.span, CALL_SPAN);
        assert_eq!(error.message, message);
    }

    /// A call of a function on two nodes of these types, in `context`.
    fn binary(left: NqlType, right: NqlType, context: Cardinality) -> MockCall {
        let mut plan = Plan::new();
        let left = add_scan(&mut plan, "l", left);
        let right = add_scan(&mut plan, "r", right);
        MockCall::new(plan, context)
            .with_argument("left", left)
            .with_argument("right", right)
    }

    #[test]
    fn a_scalar_function_of_single_values() {
        let mut call = binary(int_type(), optional(int_type()), vec![]);

        let id = sum().build(&mut call).unwrap();

        assert_eq!(call.asked, ["left", "right"]);
        assert_eq!(call.plan.output_type(id), &optional(int_type()));
        assert!(call.spans.is_empty());
    }

    #[test]
    fn a_scalar_function_casts_and_lifts_its_arguments() {
        let a = axis("xs");
        let mut call = binary(int_type(), lists(float_type(), &[&a]), vec![]);

        let id = sum().build(&mut call).unwrap();

        // The cast is before the lift, and each has its argument's span.
        assert_eq!(
            written(&call, id),
            "%0 = scan \"l\" : int\n\
             %1 = cast %0 to float : float\n\
             %2 = scan \"r\" : float @ (A,)\n\
             %3 = lift %1 to %2 zip_depth 0 depth 1 : float @ (A,)\n\
             %4 = function + (%3, %2) : float @ (A,)\n"
        );
        let mut spans: Vec<Span> = call.spans.values().copied().collect();
        spans.sort_by_key(|span| span.start);
        assert_eq!(spans, [Span::new(0, 1), Span::new(0, 1)]);
    }

    #[test]
    fn a_scalar_function_pairs_one_value_per_row_with_the_rows_list() {
        let (a, b) = (axis("a"), axis("b"));
        let context = vec![a.clone()];
        let left = lists(int_type(), &[&a]);
        let mut call = binary(left, lists(int_type(), &[&a, &b]), context.clone());

        let id = sum().build(&mut call).unwrap();

        assert_eq!(call.plan.output_type(id), &lists(int_type(), &[&a, &b]));
        // Without a list past the context, nothing is lifted.
        let row = lists(int_type(), &[&a]);
        let mut call = binary(row.clone(), row.clone(), context);
        let id = sum().build(&mut call).unwrap();
        assert_eq!(call.plan.output_type(id), &row);
        assert_eq!(call.plan.len(), 3);
    }

    #[test]
    fn a_scalar_functions_errors() {
        let mut call = binary(text_type(), int_type(), vec![]);
        let built = sum().build(&mut call);
        assert_annotation(built, "function '+' not supported for these types");

        let mut plan = Plan::new();
        let operand = add_scan(&mut plan, "t", text_type());
        let mut call = MockCall::new(plan, vec![]).with_argument("operand", operand);
        let negation = ScalarFunction::new(scalar_op("-", signatures(&[(&["int"], "int")])));
        let built = negation.build(&mut call);
        assert_annotation(built, "function '-' not supported for this type");

        let tied = signatures(&[(&["int", "float"], "bool"), (&["float", "int"], "bool")]);
        let mut call = binary(int_type(), int_type(), vec![]);
        let built = ScalarFunction::new(scalar_op("<", tied)).build(&mut call);
        assert_annotation(
            built,
            "function '<' is ambiguous for these types: \
             several signatures need the same number of conversions",
        );

        let (a, b) = (axis("a"), axis("b"));
        let mut call = binary(lists(int_type(), &[&a]), lists(int_type(), &[&b]), vec![]);
        let built = sum().build(&mut call);
        assert_annotation(
            built,
            "function '+' cannot be applied between two lists; \
             write it inside a value projection, e.g. items.(count * price)",
        );
    }

    // --- AggregateFunction::build --------------------------------------------

    /// A call of an aggregate on a node of type `operand`, in `context`.
    fn folding(operand: NqlType, context: Cardinality) -> MockCall {
        let mut plan = Plan::new();
        let operand = add_scan(&mut plan, "xs", operand);
        MockCall::new(plan, context).with_argument("operand", operand)
    }

    fn aggregate(aggregate: TestAggregate) -> AggregateFunction {
        AggregateFunction::new(Arc::new(aggregate))
    }

    #[test]
    fn an_aggregate_folds_the_first_axis_past_the_context() {
        let (a, b) = (axis("a"), axis("b"));
        let mut call = folding(lists(bool_type(), &[&a, &b]), vec![a.clone()]);

        let id = aggregate(TestAggregate::All).build(&mut call).unwrap();

        assert_eq!(call.plan.output_type(id), &lists(bool_type(), &[&a]));
        assert_eq!(call.plan.context_depth(id), 1);
    }

    #[test]
    fn single_of_a_list_mints_its_first_list() {
        let (a, b) = (axis("a"), axis("b"));
        let mut call = folding(lists(int_type(), &[&a, &b]), vec![]);

        let id = aggregate(TestAggregate::Single).build(&mut call).unwrap();

        let cardinality = call.plan.output_type(id).cardinality();
        assert_eq!(cardinality.len(), 1);
        assert_eq!(*cardinality[0].alignment.origin(), {
            crate::types::alignment::Origin::Minted(Minted::Picked)
        });
    }

    #[test]
    fn an_aggregate_casts_the_operand_its_signature_takes_converted() {
        let a = axis("xs");
        let mut call = folding(lists(int_type(), &[&a]), vec![]);

        let id = aggregate(TestAggregate::Avg).build(&mut call).unwrap();

        assert_eq!(
            written(&call, id),
            "%0 = scan \"xs\" : int @ (A,)\n\
             %1 = cast %0 to float : float @ (A,)\n\
             %2 = aggregate avg %1 : float?\n"
        );
        assert_eq!(
            call.spans.values().copied().collect::<Vec<_>>(),
            [Span::new(0, 1)]
        );
    }

    #[test]
    fn an_aggregate_of_an_optional_list_is_optional() {
        let (a, b) = (axis("a"), axis("b"));
        let maybe = optional_axis(&b);
        let mut call = folding(lists(int_type(), &[&a, &maybe]), vec![a.clone()]);

        let id = aggregate(TestAggregate::Count).build(&mut call).unwrap();

        assert_eq!(
            call.plan.output_type(id),
            &lists(optional(int_type()), &[&a])
        );
    }

    #[test]
    fn an_aggregates_errors() {
        let mut call = folding(bool_type(), vec![]);
        let built = aggregate(TestAggregate::All).build(&mut call);
        assert_annotation(
            built,
            "aggregate 'all' operand has nothing to fold beneath the enclosing context",
        );

        let mut call = folding(lists(text_type(), &[&axis("xs")]), vec![]);
        let built = aggregate(TestAggregate::All).build(&mut call);
        assert_annotation(built, "aggregate 'all' not supported for this type");
    }

    #[test]
    fn a_literal_argument_is_lifted_to_the_rows_of_a_list() {
        let a = axis("xs");
        let mut plan = Plan::new();
        let xs = add_scan(&mut plan, "xs", lists(int_type(), &[&a]));
        let one = literal(&mut plan, 1);
        let mut call = MockCall::new(plan, vec![])
            .with_argument("left", xs)
            .with_argument("right", one);

        let id = sum().build(&mut call).unwrap();

        assert!(written(&call, id).contains("lift %1 to %0 zip_depth 0 depth 1"));
        assert_eq!(call.spans.values().next(), Some(&Span::new(1, 2)));
    }
}
