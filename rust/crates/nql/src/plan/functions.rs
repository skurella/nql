//! Functions: signatures and their choice, the declarations of scalar
//! functions (the operators among them), aggregates and list functions, and
//! the function catalog. Port of `functions/{signatures,kernels,declarations,
//! catalog}.py`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::plan::derive::{
    constant_of, constant_rows, implicitly, is_reference, retyped, Constant,
};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::syntax::span::Span;
use crate::types::alignments::with_fresh_first_lists;
use crate::types::cardinality::{prefix, same_cardinality, Cardinality, Minted};
use crate::types::domain::{holds, Domain};
use crate::types::element::{Kind, PrimitiveType};
use crate::types::syntax::type_syntax;
use crate::types::ty::{
    cardinality_of, element_kind, element_of, is_optional_at, list_depth, strip, wrap, NqlType,
};
use crate::types::value::Value;

// --- Signatures --------------------------------------------------------------

/// A scalar function's implementation for one signature: one element per
/// operand, never a list. It gets present, non-error values, except for a
/// function that takes null and error elements, whose kernel sees them and
/// decides. An `Err` becomes an error value.
pub type ScalarKernel = fn(&[&Value]) -> Result<Value, String>;
/// An aggregate's implementation: folds the elements of a list.
pub type AggregateKernel = fn(&[Value]) -> Result<Value, String>;

type ScalarFn = dyn Fn(&[&Value]) -> Result<Value, String> + Send + Sync;
type FoldFn = dyn Fn(&[Value]) -> Result<Value, String> + Send + Sync;

/// The implementation of a chosen scalar signature: a declared
/// `ScalarKernel`, or one derived from its types, which holds what it needs.
#[derive(Clone)]
pub struct Kernel(Arc<ScalarFn>);

impl Kernel {
    pub fn new(
        kernel: impl Fn(&[&Value]) -> Result<Value, String> + Send + Sync + 'static,
    ) -> Kernel {
        Kernel(Arc::new(kernel))
    }

    pub fn call(&self, operands: &[&Value]) -> Result<Value, String> {
        (self.0)(operands)
    }
}

impl fmt::Debug for Kernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Kernel")
    }
}

/// `Kernel`, of an aggregate.
#[derive(Clone)]
pub struct Fold(Arc<FoldFn>);

impl Fold {
    pub fn new(fold: impl Fn(&[Value]) -> Result<Value, String> + Send + Sync + 'static) -> Fold {
        Fold(Arc::new(fold))
    }

    pub fn call(&self, elements: &[Value]) -> Result<Value, String> {
        (self.0)(elements)
    }
}

/// Why a function derives no signature for the types of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underived {
    /// It takes types like these, but the two have no type in common.
    NoCommonType,
    /// It takes no such types.
    NotTaken,
    /// It orders values, and those of one of the types have no order.
    NoOrder,
}

/// A scalar function's signature for types it declares none for, derived from
/// what the types hold: an operator's (`std::derived`), or a library
/// function's for the types of a family (`lower` of a package's
/// `varchar(20)`).
pub type DeriveSignature = fn(&[&PrimitiveType]) -> Result<Signature<Kernel>, Underived>;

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
pub enum Default {
    /// The whole element, the `{*}` struct: group's `by:` key.
    AllFields,
    /// The applied-to list as `value`, the `{value: it}` struct: group's
    /// `into:`.
    ItAsValue,
    /// None: the call is refused without it.
    Required,
}

/// A parameter of a function: its name, its type, how a call passes it and,
/// for a parameter passed by name, the argument a call that leaves it out
/// takes. `example` is an argument that would do, which an error about an
/// invalid argument shows. A signature's parameter has the element type it
/// takes; a parameter of a list function has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub name: &'static str,
    pub ty: Option<PrimitiveType>,
    pub passed_by: PassedBy,
    pub default: Option<Default>,
    pub example: Option<&'static str>,
}

impl Parameter {
    /// A parameter passed by position.
    pub fn positional(name: &'static str, ty: Option<PrimitiveType>) -> Parameter {
        Parameter {
            name,
            ty,
            passed_by: PassedBy::Position,
            default: None,
            example: None,
        }
    }

    /// A parameter passed by name, with no type, which takes `default` when a
    /// call leaves it out.
    pub fn named(name: &'static str, default: Default, example: &'static str) -> Parameter {
        Parameter {
            name,
            ty: None,
            passed_by: PassedBy::Name,
            default: Some(default),
            example: Some(example),
        }
    }
}

/// The number of `parameters` a call passes by position.
pub fn positional_parameter_count(parameters: &[Parameter]) -> usize {
    parameters
        .iter()
        .filter(|p| p.passed_by == PassedBy::Position)
        .count()
}

/// Whether the values of `ty` are only equal or not.
pub fn is_opaque(ty: &PrimitiveType) -> bool {
    matches!(ty.domain(), Domain::Opaque(_))
}

/// What ordering a value of the opaque type `ty` says.
pub fn no_order(ty: &PrimitiveType) -> String {
    format!("values of {} have no order", ty.qualified_name())
}

/// A library function's derived signature, whose kernel is a plain function:
/// None where it takes no such types.
pub fn derived_from(
    signature: Option<Signature<ScalarKernel>>,
) -> Result<Signature<Kernel>, Underived> {
    let signature = signature.ok_or(Underived::NotTaken)?;
    let kernel = signature.kernel;
    let kernel = match signature.result.domain() {
        // A kernel computes in `i128` or `i64`, past a narrower type's bounds.
        domain @ Domain::Integer { .. } => {
            let domain = domain.clone();
            Kernel::new(move |operands| {
                let value = kernel(operands)?;
                let null = matches!(value, Value::Null);
                if null || holds(&domain, &value) {
                    Ok(value)
                } else {
                    Err("integer overflow".to_string())
                }
            })
        }
        _ => Kernel::new(kernel),
    };
    Ok(Signature {
        parameters: signature.parameters,
        result: signature.result,
        kernel,
    })
}

/// A scalar function or aggregate declared for one list of parameter element
/// types: the result's element type and the implementation.
#[derive(Clone, Debug)]
pub struct Signature<K> {
    pub parameters: Vec<Parameter>,
    pub result: PrimitiveType,
    pub kernel: K,
}

impl<K> Signature<K> {
    /// A signature whose parameters, passed by position, are `(name, type)`.
    pub fn new(
        parameters: &[(&'static str, PrimitiveType)],
        result: PrimitiveType,
        kernel: K,
    ) -> Signature<K> {
        let names: HashSet<&str> = parameters.iter().map(|(name, _)| *name).collect();
        assert!(
            names.len() == parameters.len(),
            "parameter names repeat a name"
        );
        Signature {
            parameters: parameters
                .iter()
                .map(|(name, ty)| Parameter::positional(name, Some(ty.clone())))
                .collect(),
            result,
            kernel,
        }
    }

    /// The element type of each parameter.
    pub fn parameter_types(&self) -> Vec<&PrimitiveType> {
        self.parameters
            .iter()
            .map(|p| p.ty.as_ref().expect("a signature's parameter has a type"))
            .collect()
    }
}

/// There is a signature, each has at least `minimum` parameters, and at most
/// `maximum` where there is one, no two have the same parameters, and those
/// with as many parameters name them alike.
pub fn check_signatures<K>(
    owner: &str,
    signatures: &[Signature<K>],
    minimum: usize,
    maximum: Option<usize>,
) {
    assert!(!signatures.is_empty(), "{owner}: no signature");
    let mut seen = HashSet::new();
    let mut names_by_count: HashMap<usize, Vec<&str>> = HashMap::new();
    for signature in signatures {
        let count = signature.parameters.len();
        assert!(
            count >= minimum,
            "{owner}: a signature takes {count} parameter(s)"
        );
        if let Some(maximum) = maximum {
            assert!(
                count <= maximum,
                "{owner}: a signature takes {count} parameter(s)"
            );
        }
        assert!(
            seen.insert(signature.parameter_types()),
            "{owner}: a signature is declared twice"
        );
        let names: Vec<&str> = signature.parameters.iter().map(|p| p.name).collect();
        let first = names_by_count.entry(count).or_insert_with(|| names.clone());
        assert!(
            first == &names,
            "{owner}: signatures with {count} parameter(s) name them differently"
        );
    }
}

/// The signature chosen for a call (by index into the signatures), and per
/// argument the conversion declared implicit that it needs, or None where the
/// argument's element is the parameter's type.
#[derive(Clone, Debug)]
pub struct SignatureChoice {
    pub index: usize,
    pub conversions: Vec<Option<Conversion>>,
}

impl SignatureChoice {
    pub fn new(
        parameters: &[&PrimitiveType],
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
                    &conversion.target == *parameter,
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

/// The signature for a call whose arguments have these element kinds, among
/// those with as many parameters as there are arguments (`-` has signatures
/// of one and of two). A signature fits when each argument is its parameter's
/// type or converts to it by one conversion declared implicit; chains are not
/// followed. Of those that fit, the one needing the fewest conversions in
/// total is chosen, so an exact match wins; several with the fewest are a tie.
pub fn choose_signature<K>(
    signatures: &[Signature<K>],
    arguments: &[&Kind],
    type_catalog: &dyn TypeCatalog,
) -> Result<SignatureChoice, NoSignature> {
    let mut fits: Vec<SignatureChoice> = Vec::new();
    let mut candidates = 0;
    for (index, signature) in signatures.iter().enumerate() {
        if signature.parameters.len() != arguments.len() {
            continue;
        }
        candidates += 1;
        let parameters = signature.parameter_types();
        let mut conversions: Vec<Option<Conversion>> = Vec::new();
        for (argument, parameter) in arguments.iter().zip(&parameters) {
            if argument.is_primitive(parameter) {
                conversions.push(None);
                continue;
            }
            let target = Kind::Primitive((*parameter).clone());
            let Some(conversion) = type_catalog.implicit_conversion(argument, &target) else {
                break;
            };
            conversions.push(Some(conversion));
        }
        if conversions.len() == arguments.len() {
            fits.push(SignatureChoice::new(&parameters, index, conversions));
        }
    }
    assert!(
        candidates > 0,
        "no signature takes {} argument(s)",
        arguments.len()
    );
    let Some(fewest) = fits.iter().map(SignatureChoice::conversion_count).min() else {
        return Err(NoSignature::NoneFits);
    };
    let best: Vec<SignatureChoice> = fits
        .into_iter()
        .filter(|choice| choice.conversion_count() == fewest)
        .collect();
    // Of several, the one whose parameters all convert to the others' is the
    // most specific: a package's integer is taken as an `int`, not a `float`.
    let narrower = |a: &SignatureChoice, b: &SignatureChoice| {
        let a = signatures[a.index].parameter_types();
        let b = signatures[b.index].parameter_types();
        a.iter().zip(b).all(|(a, b)| implicitly(a, b))
    };
    let most = best
        .iter()
        .position(|a| best.iter().all(|b| narrower(a, b)));
    let alone = (best.len() == 1).then_some(0);
    match alone.or(most) {
        Some(index) => Ok(best[index].clone()),
        None => Err(NoSignature::Tie),
    }
}

// --- Calls -------------------------------------------------------------------

/// An argument of a call built in the call's scope: its node, and its source
/// span, the argument as the query writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Argument {
    pub node: NodeId,
    pub span: Span,
}

/// A call of a function, as the function's `build` sees it: the call's span
/// and context K, the type catalog, and its arguments, each built when the
/// function asks for it. A function asks for each argument the call gives
/// exactly once.
pub trait Call {
    fn span(&self) -> Span;

    fn context(&self) -> Cardinality;

    /// The type catalog, whose implicit conversions a function chooses its
    /// signature with.
    fn type_catalog(&self) -> &dyn TypeCatalog;

    /// The names of the parameters the call binds.
    fn parameter_names(&self) -> Vec<&'static str>;

    /// Whether the call leaves out the argument for `name`, so that it takes
    /// the parameter's default.
    fn uses_default_argument(&self, name: &str) -> bool;

    /// The name the call writes for `name`, where it is a field written
    /// before the call in a struct around it.
    fn sibling_named(&self, name: &str) -> Option<String> {
        let _ = name;
        None
    }

    /// The argument the call gives for `name`, built in the call's scope.
    fn argument(&mut self, name: &str) -> Result<Argument, NqlError>;

    /// `producer` lifted to `donor` when it is shorter: it is one value per
    /// row of the context, so it is zipped with all its axes; the lift's
    /// source is `span`. Otherwise `producer` itself.
    fn lift(&mut self, producer: NodeId, donor: NodeId, span: Span) -> NodeId;

    /// A literal `value` of type `ty`, in the rows of `rows` (a donor and
    /// depth), whose source is `span`: a constant taken at another type.
    fn literal(
        &mut self,
        value: Value,
        ty: PrimitiveType,
        rows: Option<(NodeId, usize)>,
        span: Span,
    ) -> NodeId;

    /// `node`, whose type past the context is to be `target`'s under its list
    /// levels: converted where it is not (`derive::unified`); its source is
    /// `span`.
    fn coerce(&mut self, node: NodeId, target: &NqlType, span: Span) -> NodeId;

    /// Starts a trial build, which `undo` forgets.
    fn trial(&mut self);

    /// Forgets all that was built since `trial`.
    fn undo(&mut self);

    /// `operand` converted by `conversion`, a cast whose source is `span`.
    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId;

    /// The struct the call gives for parameter `name`, built once per element
    /// of `to`, whose fields are in scope by name; its binder, or `it`, names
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

    /// Whether the call writes a struct literal for `name`.
    fn argument_is_struct(&self, name: &str) -> bool {
        let _ = name;
        false
    }

    /// The expression the call gives for `name`, which may start with a
    /// binder, built once per immediate element of `to` with the element's
    /// fields in scope by name and the binder, or `it`, naming the element,
    /// as the body of `to.(...)` is.
    fn apply_expression(&mut self, name: &str, to: NodeId) -> Result<NodeId, NqlError> {
        let _ = (name, to);
        unimplemented!("this call applies no expression")
    }

    /// Shows `node`, which the function built, as coming from `span` of the
    /// query. A function gives a span to each node it builds other than its
    /// result, which shows the call's.
    fn set_span(&mut self, node: NodeId, span: Span);

    /// The span of the field of the argument `name`, already applied, that
    /// produced its output field `field`.
    fn function_span(&self, name: &str, field: &str) -> Span;

    /// The plan built so far.
    fn plan(&self) -> &Plan;

    /// Adds a node to the plan (`Plan::add`).
    fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId;
}

/// A function a query calls, by its name or, for an operator, by its symbol or
/// keyword (`+`, `and`). `build` types a call and builds its node; it asks the
/// call for each argument when it needs it, so it decides the order of its
/// checks.
pub trait Function: Send + Sync {
    fn name(&self) -> &str;

    /// The parameter lists a call binds one of: a scalar function's are its
    /// signatures' parameters, and a list function has one.
    fn signatures_parameters(&self) -> Vec<&[Parameter]>;

    /// What tooling lists the function by.
    fn doc(&self) -> Option<Doc> {
        None
    }

    /// This function as a scalar function, if it is one.
    fn as_scalar(self: Arc<Self>) -> Option<Arc<ScalarFunction>> {
        None
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError>;
}

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// The types a call gives, for an error that refuses them.
fn given(call: &dyn Call, arguments: &[Argument]) -> String {
    let types: Vec<String> = arguments
        .iter()
        .map(|argument| type_syntax(element_of(call.plan().ty(argument.node))))
        .collect();
    format!("the argument types are {}", types.join(" and "))
}

// --- Scalar functions ------------------------------------------------------------

/// What is wrong with the arguments a call writes as literals, such as a
/// regex that does not compile: one entry per argument, None where it is not
/// a literal.
pub type LiteralCheck = fn(&[Option<&Value>]) -> Result<(), String>;

/// What tooling lists a function by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Doc {
    pub summary: &'static str,
    /// A query that calls the function.
    pub example: &'static str,
}

/// Which arguments a function's result never decreases in, the other
/// arguments unchanged, in its signatures of `parameters` parameters: `-` is
/// monotone as a subtraction and not as a negation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monotone {
    pub parameters: usize,
    pub arguments: &'static [usize],
}

/// A function applied pointwise to single values, at most one of its arguments
/// a list in each row of the context K, lifted as an operator's operand is.
/// The operators other than `??` and `!` are scalar functions.
/// `takes_null_and_error_elements` says whether its kernels get elements that
/// are null or error values and decide what they mean, as `and` and `or` do;
/// otherwise an element that is an error value gives that error, and else a
/// null element gives null.
#[derive(Clone, Debug)]
pub struct ScalarFunction {
    pub name: String,
    pub signatures: Vec<Signature<ScalarKernel>>,
    pub takes_null_and_error_elements: bool,
    pub derived: Option<DeriveSignature>,
    /// Whether the arguments are values of one kind, so that a constant among
    /// two takes the other's type.
    pub alike: bool,
    /// Whether the result may be null although no argument is: `extract`
    /// where nothing matches.
    pub optional_result: bool,
    pub check_literals: Option<LiteralCheck>,
    pub monotone: Option<Monotone>,
    pub doc: Option<Doc>,
}

impl ScalarFunction {
    pub fn new(
        name: &str,
        signatures: Vec<Signature<ScalarKernel>>,
        takes_null_and_error_elements: bool,
    ) -> ScalarFunction {
        check_signatures(name, &signatures, 1, None);
        ScalarFunction {
            name: name.to_string(),
            signatures,
            takes_null_and_error_elements,
            derived: None,
            alike: false,
            optional_result: false,
            check_literals: None,
            monotone: None,
            doc: None,
        }
    }

    /// The arguments that are literals, checked by `check_literals`.
    fn check_arguments(&self, plan: &Plan, arguments: &[Argument]) -> Result<(), NqlError> {
        let Some(check) = self.check_literals else {
            return Ok(());
        };
        let literals: Vec<Option<&Value>> = arguments
            .iter()
            .map(|argument| {
                let mut node = argument.node;
                while let NodeKind::Lift { producer, .. } = plan.kind(node) {
                    node = *producer;
                }
                match plan.kind(node) {
                    NodeKind::Literal { value } => Some(value),
                    _ => None,
                }
            })
            .collect();
        match check(&literals) {
            Ok(()) => Ok(()),
            Err(message) => Err(annotation_error(
                format!("function '{}': {message}", self.name),
                arguments.last().expect("a checked argument").span,
            )),
        }
    }

    /// This function, with `derive` for the types it declares no signature
    /// for, as an operator: its two arguments are alike.
    pub fn with_derived(mut self, derive: DeriveSignature) -> ScalarFunction {
        self.derived = Some(derive);
        self.alike = true;
        self
    }

    /// The signature for `arguments`: a declared one where they are all of the
    /// reference's types and one fits, else the derived one, with constants
    /// taken at the other argument's type. Rewrites `arguments` to the nodes
    /// the signature takes.
    fn choose(
        &self,
        call: &mut dyn Call,
        arguments: &mut [Argument],
    ) -> Result<(ScalarSignature, Vec<Option<Conversion>>), NqlError> {
        let these = if arguments.len() == 1 {
            "this type"
        } else {
            "these types"
        };
        let what = format!("function '{}'", self.name);
        let kinds = |call: &dyn Call, arguments: &[Argument]| -> Vec<Kind> {
            arguments
                .iter()
                .map(|argument| element_kind(call.plan().ty(argument.node)).clone())
                .collect()
        };
        let before = kinds(call, arguments);
        let primitives: Option<Vec<&PrimitiveType>> =
            before.iter().map(Kind::as_primitive).collect();
        let reference = primitives
            .as_ref()
            .is_some_and(|types| types.iter().all(|ty| is_reference(ty)));
        let refused: Vec<&Kind> = before.iter().collect();

        // A declared signature.
        let derive = self.derived.filter(|_| primitives.is_some());
        if reference || derive.is_none() {
            match choose_signature(&self.signatures, &refused, call.type_catalog()) {
                Ok(choice) => {
                    let signature =
                        ScalarSignature::declared(&self.signatures[choice.index], choice.index);
                    return Ok((signature.of(self), choice.conversions));
                }
                Err(NoSignature::NoneFits) if derive.is_some() => {}
                Err(NoSignature::NoneFits) => {
                    let error =
                        annotation_error(format!("{what} not supported for {these}"), call.span());
                    return Err(error.with_note(given(call, arguments)));
                }
                Err(NoSignature::Tie) => {
                    return Err(annotation_error(
                        format!(
                            "{what} is ambiguous for {these}: \
                             several signatures need the same number of conversions"
                        ),
                        call.span(),
                    ));
                }
            }
        }
        let derive = derive.expect("a signature is derived");

        // A constant takes the type of the other argument.
        if self.alike && arguments.len() == 2 {
            // A text is read at the other's type only to be compared.
            let arithmetic = matches!(&*self.name, "+" | "-" | "*" | "/" | "//" | "%");
            retype_constants(call, arguments, !arithmetic)?;
        }
        let after = kinds(call, arguments);
        let types: Vec<&PrimitiveType> = after
            .iter()
            .map(|kind| kind.as_primitive().expect("a primitive stays one"))
            .collect();
        match derive(&types) {
            Ok(signature) => {
                let conversions = vec![None; arguments.len()];
                Ok((ScalarSignature::derived(signature).of(self), conversions))
            }
            // Of the reference's types alone, the message is the reference's.
            Err(_) if reference => Err(annotation_error(
                format!("{what} not supported for {these}"),
                call.span(),
            )
            .with_note(given(call, arguments))),
            Err(why) => {
                let names: Vec<&str> = types.iter().map(|t| t.qualified_name()).collect();
                let names = names.join(" and ");
                let word = self.name.starts_with(|c: char| c.is_ascii_alphabetic());
                let kind = if word && !matches!(self.name.as_str(), "and" | "or" | "not") {
                    "function"
                } else {
                    "operator"
                };
                let message = match why {
                    Underived::NoOrder => {
                        let opaque = types.iter().find(|t| is_opaque(t));
                        no_order(opaque.expect("a type without an order"))
                    }
                    Underived::NoCommonType => {
                        format!("{names} have no common type; cast one of them")
                    }
                    Underived::NotTaken => format!("{kind} '{}' takes no {names}", self.name),
                };
                Err(annotation_error(message, call.span()))
            }
        }
    }
}

/// Takes a constant argument of two at the other's type, when that type, or
/// the one it widens to, holds it.
fn retype_constants(
    call: &mut dyn Call,
    arguments: &mut [Argument],
    compared: bool,
) -> Result<(), NqlError> {
    for (index, other) in [(0, 1), (1, 0)] {
        let plan = call.plan();
        let own = element_kind(plan.ty(arguments[index].node)).as_primitive();
        let target = element_kind(plan.ty(arguments[other].node)).as_primitive();
        let (Some(own), Some(target)) = (own, target) else {
            continue;
        };
        if own == target {
            continue;
        }
        // Two constants keep their types, and so do the reference's numbers,
        // whose conversions are declared.
        let numeric = matches!(target.qualified_name(), "int" | "float");
        if numeric || constant_of(plan, arguments[other].node).is_some() {
            continue;
        }
        let Some(constant) = constant_of(plan, arguments[index].node) else {
            continue;
        };
        if !compared && matches!(constant, Constant::Text(_)) {
            continue;
        }
        let target = target.clone();
        let rows = constant_rows(plan, arguments[index].node);
        let span = arguments[index].span;
        let retyped = retyped(&constant, &target, compared)
            .map_err(|message| annotation_error(message, span))?;
        if let Some((ty, value)) = retyped {
            arguments[index].node = call.literal(value, ty, rows, span);
            return Ok(());
        }
    }
    Ok(())
}

/// What an LQP node holds of a scalar function's signature: the function, the
/// signature, and which of the declared ones it is, None for a derived one.
#[derive(Clone, Debug)]
pub struct ScalarSignature {
    pub function: Arc<ScalarFunction>,
    pub index: Option<usize>,
    signature: Signature<Kernel>,
}

/// A signature before it is known whose it is.
struct Chosen(Signature<Kernel>, Option<usize>);

impl Chosen {
    fn of(self, function: &ScalarFunction) -> ScalarSignature {
        ScalarSignature {
            function: Arc::new(function.clone()),
            index: self.1,
            signature: self.0,
        }
    }
}

impl ScalarSignature {
    /// The declared signature `index` of `function`.
    pub fn new(function: Arc<ScalarFunction>, index: usize) -> ScalarSignature {
        assert!(
            index < function.signatures.len(),
            "{} has no signature {index}",
            function.name
        );
        let signature = ScalarSignature::declared(&function.signatures[index], index).0;
        ScalarSignature {
            function,
            index: Some(index),
            signature,
        }
    }

    fn declared(signature: &Signature<ScalarKernel>, index: usize) -> Chosen {
        let kernel = signature.kernel;
        let signature = Signature {
            parameters: signature.parameters.clone(),
            result: signature.result.clone(),
            kernel: Kernel::new(kernel),
        };
        Chosen(signature, Some(index))
    }

    fn derived(signature: Signature<Kernel>) -> Chosen {
        Chosen(signature, None)
    }

    pub fn signature(&self) -> &Signature<Kernel> {
        &self.signature
    }

    /// The arguments the result never decreases in, the others unchanged: for
    /// a time it bounds, a planner knows what of the result is still to come.
    pub fn monotone_in(&self) -> &'static [usize] {
        match self.function.monotone {
            Some(monotone) if monotone.parameters == self.signature.parameters.len() => {
                monotone.arguments
            }
            _ => &[],
        }
    }
}

impl Function for ScalarFunction {
    fn name(&self) -> &str {
        &self.name
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        self.signatures
            .iter()
            .map(|s| s.parameters.as_slice())
            .collect()
    }

    fn as_scalar(self: Arc<Self>) -> Option<Arc<ScalarFunction>> {
        Some(self)
    }

    fn doc(&self) -> Option<Doc> {
        self.doc
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let mut arguments = Vec::new();
        for name in call.parameter_names() {
            arguments.push(call.argument(name)?);
        }

        // The signature for the arguments' element types.
        let what = format!("function '{}'", self.name);
        let (signature, conversions) = self.choose(call, &mut arguments)?;
        self.check_arguments(call.plan(), &arguments)?;

        // Each argument the signature converts is cast first, so one that is
        // lifted below is converted once per row of the context.
        let converted: Vec<NodeId> = arguments
            .iter()
            .zip(&conversions)
            .map(|(argument, conversion)| match conversion {
                None => argument.node,
                Some(conversion) => call.cast(argument.node, conversion, argument.span),
            })
            .collect();

        // Every argument starts with the context K; those longer than K are
        // lists.
        let context = call.context();
        let depth = context.len();
        for argument in &converted {
            assert!(same_cardinality(
                prefix(&cardinality_of(call.plan().ty(*argument)), depth),
                &context
            ));
        }
        let lists: Vec<NodeId> = converted
            .iter()
            .copied()
            .filter(|argument| list_depth(call.plan().ty(*argument)) > depth)
            .collect();

        // The other arguments are one value per row of K: pair each with the
        // rows of the list argument. With no list argument nothing is lifted.
        let (lifted, cardinality) = match lists.as_slice() {
            [] => (converted, context),
            [donor] => {
                let donor = *donor;
                let lifted = converted
                    .iter()
                    .zip(&arguments)
                    .map(|(argument, original)| call.lift(*argument, donor, original.span))
                    .collect();
                (lifted, cardinality_of(call.plan().ty(donor)))
            }
            _ => {
                // Which elements of two lists pair is not decided by their
                // cardinalities.
                return Err(annotation_error(
                    format!(
                        "{what} cannot be applied between two lists; \
                         write it inside a value projection, e.g. items.(count * price)"
                    ),
                    call.span(),
                ));
            }
        };

        // A null argument gives null. The lifted arguments share their axes, so
        // only the element can differ.
        let optional = lifted
            .iter()
            .any(|argument| element_of(call.plan().ty(*argument)).optional);
        let result = signature.signature().result.clone();
        let optional = optional || self.optional_result;
        let output_type = wrap(NqlType::new(result, optional), &cardinality);
        Ok(call.add(
            NodeKind::Function {
                signature,
                arguments: lifted,
            },
            output_type,
        ))
    }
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

    /// The aggregate's signature for `element`, the type of one element of the
    /// folded list, or a message saying why there is none. The signature's
    /// `element` is the one it takes: `element` itself, or, where `element`
    /// must be converted first by a conversion `types` declares implicit
    /// (`avg` of ints), the type it is converted to.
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
/// `Aggregate::signature_for` gives and an aggregate node holds: the aggregate
/// that declares it, the type of one element it folds (after an implicit cast
/// where there is one), the type of the result, one per row of the enclosing
/// context, and the implementation.
#[derive(Clone)]
pub struct AggregateSignature {
    pub declared_by: Arc<dyn Aggregate>,
    pub element: NqlType,
    pub result: NqlType,
    pub kernel: Fold,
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

/// An aggregate called as a list function: it folds the first axis of its
/// operand past K into one value per row of K, which may be a list
/// (`single`).
#[derive(Clone)]
pub struct AggregateFunction {
    pub aggregate: Arc<dyn Aggregate>,
    parameters: Vec<Parameter>,
}

impl AggregateFunction {
    pub fn new(aggregate: Arc<dyn Aggregate>) -> AggregateFunction {
        AggregateFunction {
            aggregate,
            parameters: vec![Parameter::positional("operand", None)],
        }
    }
}

impl Function for AggregateFunction {
    fn name(&self) -> &str {
        self.aggregate.name()
    }

    fn doc(&self) -> Option<Doc> {
        let (summary, example) = match self.name() {
            "count" => ("The number of elements.", "count([10, 20, 30])"),
            "sum" => ("The total of the numbers; 0 for none.", "sum([1, 2, 3])"),
            "min" => ("The smallest; null for none.", "min([3, 1, 2])"),
            "max" => ("The largest; null for none.", "max([3, 1, 2])"),
            "avg" => ("The mean; null for none.", "avg([1, 2, 6])"),
            "any" => ("Whether one of them is true.", "any([1, 2].(it > 1))"),
            "all" => ("Whether all of them are true.", "all([1, 2].(it > 1))"),
            "single" => ("The one element of a list that has one.", "single([7])"),
            _ => return None,
        };
        Some(Doc { summary, example })
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    /// An aggregate's result is at its context K: the cardinality of the
    /// innermost enclosing projection, value projection, filter predicate, or
    /// `group` `by:` or `into:` struct (`()` at top level). Its operand starts
    /// with K, and it folds the first axis of the operand past K.
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let name = self.aggregate.name();
        // Fold the operand's first axis past the enclosing context.
        let argument = call.argument("operand")?;
        let mut operand = argument.node;
        let operand_type = call.plan().ty(operand).clone();
        let cardinality = call.context();
        if list_depth(&operand_type) <= cardinality.len() {
            let mut message = format!(
                "aggregate '{name}' operand has nothing to fold beneath the enclosing context"
            );
            if let Some(sibling) = call.sibling_named("operand") {
                message += &format!(
                    "; '{sibling}' is the field written before it here, one value and not a list"
                );
            }
            return Err(annotation_error(message, call.span()));
        }

        // The type of one element of the folded list.
        let element = strip(&operand_type, cardinality.len() + 1).clone();

        // The aggregate's signature for that element folds the operand, cast
        // where the signature takes the element converted.
        let signature = match self
            .aggregate
            .clone()
            .signature_for(&element, call.type_catalog())
        {
            Ok(signature) => signature,
            Err(message) => {
                let of = match element_kind(&element) {
                    Kind::Struct(_) => "structs, so a field is named first".to_string(),
                    Kind::Primitive(p) => format!("of type {}", p.qualified_name()),
                    Kind::List(_) => "lists".to_string(),
                };
                let note = format!("the elements are {of}");
                return Err(annotation_error(message, call.span()).with_note(note));
            }
        };
        if element_kind(&signature.element) != element_kind(&element) {
            let conversion = call
                .type_catalog()
                .implicit_conversion(element_kind(&element), element_kind(&signature.element))
                .unwrap_or_else(|| {
                    panic!(
                        "no implicit conversion from {element:?} to {:?}",
                        signature.element
                    )
                });
            operand = call.cast(operand, &conversion, argument.span);
        }

        // The result's first lists leave the rows of the folded list they were
        // in, so they get fresh alignments; a result that is a list keeps its
        // axes after K.
        let mut output_per_row = with_fresh_first_lists(&signature.result, Minted::Picked);
        // Of an optional list, the result is null where the list is.
        if is_optional_at(&operand_type, cardinality.len()) {
            output_per_row.optional = true;
        }
        let output_type = wrap(output_per_row, &cardinality);
        Ok(call.add(NodeKind::Aggregate { signature, operand }, output_type))
    }
}

// --- The catalog ------------------------------------------------------------------

/// The functions a query may call: by name, or, for an operator, by its symbol
/// or keyword (`+`, `and`). One table holds both: `-` is one scalar function,
/// whose signatures have one parameter (negation) or two (subtraction).
#[derive(Clone, Default)]
pub struct FunctionCatalog {
    pub functions: BTreeMap<String, Arc<dyn Function>>,
}

impl FunctionCatalog {
    pub fn new() -> FunctionCatalog {
        FunctionCatalog::default()
    }

    pub fn insert(&mut self, function: Arc<dyn Function>) {
        self.functions.insert(function.name().to_string(), function);
    }

    /// The function called `name`, or None: a query may name any function,
    /// and a catalog need not declare every operator.
    pub fn function(&self, name: &str) -> Option<Arc<dyn Function>> {
        self.functions.get(name).cloned()
    }
}
