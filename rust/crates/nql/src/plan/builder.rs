//! Builds the LQP of a query in one walk over its AST, resolving names and
//! checking types as it goes; a query that does not type-check gives an
//! `NqlError` of kind `Annotation` (or `Unsupported`). Port of
//! `planner/lqp/builder.py`.
//!
//! Each visit returns the node's id, and the node's type is that node's
//! `output_type`: inside a context `K`, its cardinality starts with `K`
//! (docs/implementation/lifts.md).
//!
//! Per docs/implementation/lqp.md, the LQP is a single-tier DAG:
//!
//! - Sibling references inside a struct lower to direct edges into the bound
//!   node's already-built node.
//! - Name references that cross the input frame of a projection, value
//!   projection or filter lower to a `FieldAccess` wrapping that input's node.
//! - The dot-access syntax (`.foo`) always lowers to a `FieldAccess`.
//! - There is one `FieldAccess` per producer and field, however the query
//!   reads the field (`field_access`).
//! - A name reference, literal or struct without fields whose value is at a
//!   shorter context than its own is wrapped in a `Lift` over the context's
//!   input; a binary operator lifts an operand that is one value per row to
//!   the other operand, and `group` its output rows when they have no fields.
//!   No other node lifts.
//!
//! Each visit, and each function's `build`, checks what the query could get
//! wrong about a node before it builds that node, so a node's own invariants
//! (`Plan::add`) never report a user's error.
//!
//! No optimization passes run here; this is the literal AST-built form.
//!
//! The type catalog gives literals their types and values, and its
//! conversions declared implicit are the casts the builder inserts: where the
//! signature chosen for an operator or aggregate takes another element type
//! than an argument has, and on the side of `??` whose element converts to
//! the other's (`cast`).
//!
//! A `Builder` builds one query once. The scope is a persistent value
//! (`plan::scope::Scope`, `Rc` links), not a stack: an output frame is
//! changed in place while sibling scopes are made around it, and
//! `apply_argument` enters a scope inside a call.

mod dynamic;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::error::{shadowing, ErrorKind, NqlError};
use crate::optimize::Rewritten;
use crate::package::{LinkDef, Links, Request};
use crate::plan::arguments::call_parameters;
use crate::plan::catalog::{Conversion, SchemaCatalog, TypeCatalog};
use crate::plan::derive::{
    constant_of, constant_rows, is_reference, retyped, unified, with_element, Constant,
};
use crate::plan::dynamic::{dynamic_type, is_dynamic};
use crate::plan::functions::{
    Argument, Call, Default as ParameterDefault, Function, FunctionCatalog, Parameter, PassedBy,
    ScalarFunction,
};
use crate::plan::node::{link_read_type, NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::scope::{
    bound_name, innermost_bound_frame, innermost_bound_name, resolve, visible_names,
    BoundNameFrame, Context, Frame, InputFrame, OutputFrame, Resolution, Scope,
};
use crate::plan::slots::slots;
use crate::plan::target::type_of_target;
use crate::syntax::ast::{
    self, AstId, Binder, Bracket, Expression, Field, StructProjection, ValueProjection, IT,
};
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;
use crate::types::alignments::with_fresh_first_lists;
use crate::types::cardinality::{prefix, same_cardinality, Alignment, Axis, Cardinality, Minted};
use crate::types::domain::Domain;
use crate::types::element::{FieldDef, Kind, PrimitiveType};
use crate::types::syntax::type_syntax;
use crate::types::ty::{
    cardinality_of, common_type, effective_field_type, element_kind, element_of, is_optional_at,
    list_depth, optional_at, outermost_optional_depth, present_at, relative_field_type, same_kind,
    same_type_with, strip, struct_element, wrap, NqlType,
};
use crate::types::value::{LiteralForm, TypeKind, TypeValue, Value};

mod names;

fn is_int(p: &PrimitiveType) -> bool {
    matches!(p.domain(), Domain::Integer { .. })
}

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// Where a `[…]` that wanted a list follows `.{…}`, says what it applies to.
fn of_a_projection(error: NqlError, operand: &Expression) -> NqlError {
    fn projected(expression: &Expression) -> bool {
        match expression {
            Expression::StructProjection(_) => true,
            Expression::Dot(dot) => projected(&dot.body),
            Expression::Bracket(bracket) => projected(&bracket.operand),
            _ => false,
        }
    }
    match projected(operand) {
        true => error.with_note(
            "[…] applies to what .{…} gives for each element, one struct; \
             for the list, write (xs.{…})[…]"
                .to_string(),
        ),
        false => error,
    }
}

fn unsupported_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Unsupported, message, span)
}

/// The links of the records that `*`s expanded whose key fields all came
/// through their `*`: the record's own where that is one record with all of
/// them, so that it stays the same record to `??` and the like.
fn kept_links(stars: &[(Arc<Links>, HashSet<String>)]) -> Option<Arc<Links>> {
    let mut kept = Vec::new();
    for (links, through) in stars {
        let all = links.all();
        let read = |link: &Arc<LinkDef>| link.on.iter().all(|on| through.contains(on));
        let usable: Vec<_> = all.iter().filter(|link| read(link)).cloned().collect();
        if stars.len() == 1 && usable.len() == all.len() {
            return Some(links.clone());
        }
        kept.extend(usable);
    }
    (!kept.is_empty()).then(|| Arc::new(Links::of(kept)))
}

/// Whether `name` is a field written earlier in a struct around.
fn is_sibling(plan: &Plan, scope: &Scope, name: &str) -> bool {
    for (_, frame) in scope.records() {
        match frame {
            Frame::Output(output) if output.lookup(name).is_some() => return true,
            Frame::Input(input) if input.lookup(plan, name).is_some() => return false,
            Frame::BoundName(bound) if bound.lookup(name).is_some() => return false,
            _ => {}
        }
    }
    false
}

/// Whether a dot's body is only field steps.
fn is_field_path(body: &Expression) -> bool {
    match body {
        Expression::FieldAccess(_) => true,
        Expression::Dot(dot) => is_field_path(&dot.source) && is_field_path(&dot.body),
        _ => false,
    }
}

/// Whether the value of `node` depends on `of`, not counting the rows a lift
/// takes from its donor.
fn reads(plan: &Plan, node: NodeId, of: NodeId) -> bool {
    let mut seen = HashSet::new();
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if node == of {
            return true;
        }
        if !seen.insert(node) {
            continue;
        }
        match plan.kind(node) {
            NodeKind::Lift { producer, .. } => stack.push(*producer),
            kind => stack.extend(slots(kind).into_iter().map(|slot| slot.child)),
        }
    }
    false
}

/// What a built query leaves for tooling and the executor: the plan, its
/// root, the node built for each AST node, and the source span of each node.
#[derive(Debug)]
pub struct Built {
    pub plan: Plan,
    pub root: NodeId,
    built: HashMap<AstId, NodeId>,
    spans: Vec<Option<Span>>,
    /// The equalities a rewrite made each `Match` from.
    equalities: HashMap<NodeId, Vec<NodeId>>,
}

impl Built {
    /// The plan as `rewritten`, a rewrite of this one, has it.
    pub fn rewrite(&mut self, rewritten: Rewritten) {
        let moved = |id: &NodeId| rewritten.moved[id.index()];
        for id in self.built.values_mut() {
            *id = moved(id);
        }
        self.spans = rewritten
            .from
            .iter()
            .map(|from| self.spans.get(from.index()).copied().flatten())
            .collect();
        self.equalities = rewritten.equalities;
        self.root = rewritten.root;
        self.plan = rewritten.plan;
    }

    /// The equalities the `Match` node `node` was made from, if a rewrite of
    /// this query made it.
    pub fn equalities(&self, node: NodeId) -> &[NodeId] {
        self.equalities.get(&node).map_or(&[], Vec::as_slice)
    }

    /// The node built for an AST node (or a binder, or a given function
    /// argument's struct), lifted to its context.
    pub fn lqp_of(&self, id: AstId) -> NodeId {
        *self
            .built
            .get(&id)
            .unwrap_or_else(|| panic!("no node built for {id:?}"))
    }

    /// The node built for an AST node, if any.
    pub fn try_lqp_of(&self, id: AstId) -> Option<NodeId> {
        self.built.get(&id).copied()
    }

    /// The type of a built AST node: its node's output type.
    pub fn type_of(&self, id: AstId) -> &NqlType {
        self.plan.ty(self.lqp_of(id))
    }

    /// The query text a node came from, if this builder built it.
    pub fn source_span(&self, node: NodeId) -> Option<Span> {
        self.spans.get(node.index()).copied().flatten()
    }
}

/// The builder's state before a trial build.
struct Checkpoint {
    nodes: usize,
    built: HashMap<AstId, NodeId>,
    spans: Vec<Option<Span>>,
    field_accesses: HashMap<(NodeId, String), NodeId>,
    input_scan: Option<NodeId>,
    queries: HashMap<String, NodeId>,
}

pub struct Builder<'a> {
    catalog: &'a SchemaCatalog,
    functions: &'a FunctionCatalog,
    type_catalog: &'a dyn TypeCatalog,
    plan: Plan,
    /// The node for every AST node visited so far, and for a given function
    /// argument (`group`'s `by:`) its struct.
    built: HashMap<AstId, NodeId>,
    /// Source span for each node: the first AST node that produced it, or for
    /// nodes the builder adds itself (lifts, group keys, `*` reads) the source
    /// they stand for.
    spans: Vec<Option<Span>>,
    /// The read of each field of each producer built so far: one node per
    /// producer and field (`field_access`). An early optimization, for more
    /// concise unoptimized plans; correctness does not need it.
    field_accesses: HashMap<(NodeId, String), NodeId>,
    /// Whether each bracket tried so far is an index, so that a bracket
    /// built again inside a trial (`is_index`) is not tried again: nested
    /// brackets would take exponential time.
    indexes: HashMap<(Option<String>, AstId), bool>,
    /// The scan of the input, and the node of each named query built so far:
    /// one per query, so that its rows are the same wherever it is named.
    input_scan: Option<NodeId>,
    queries: HashMap<String, NodeId>,
    expanding: Vec<String>,
    /// Whether a cast's target is being built, where type names come first.
    in_target: bool,
}

impl<'a> Builder<'a> {
    pub fn new(
        catalog: &'a SchemaCatalog,
        functions: &'a FunctionCatalog,
        type_catalog: &'a dyn TypeCatalog,
    ) -> Builder<'a> {
        Builder {
            catalog,
            functions,
            type_catalog,
            plan: Plan::new(),
            built: HashMap::new(),
            spans: Vec::new(),
            field_accesses: HashMap::new(),
            indexes: HashMap::new(),
            input_scan: None,
            queries: HashMap::new(),
            expanding: Vec::new(),
            in_target: false,
        }
    }

    /// Builds the plan of `node`.
    pub fn build(mut self, node: &Expression) -> Result<Built, NqlError> {
        let scope = self.root_scope();
        let root = self.visit(node, &scope)?;
        Ok(Built {
            plan: self.plan,
            root,
            built: self.built,
            spans: self.spans,
            equalities: HashMap::new(),
        })
    }

    // --- Nodes and their spans ---------------------------------------------

    /// Adds a node to the plan (running its checks), with no span yet.
    fn add_node(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId {
        let id = self.plan.add(kind, output_type);
        self.spans.push(None);
        id
    }

    fn set_span(&mut self, node: NodeId, span: Span) {
        self.spans[node.index()] = Some(span);
    }

    fn set_default_span(&mut self, node: NodeId, span: Span) {
        let entry = &mut self.spans[node.index()];
        if entry.is_none() {
            *entry = Some(span);
        }
    }

    fn ty(&self, node: NodeId) -> &NqlType {
        self.plan.ty(node)
    }

    // --- Visiting -------------------------------------------------------------

    /// The node of `node`, evaluated once per row of the context `K` of
    /// `scope`.
    pub fn visit(&mut self, node: &Expression, scope: &Scope) -> Result<NodeId, NqlError> {
        if node.id() != AstId::SYNTHETIC {
            assert!(!self.built.contains_key(&node.id()), "AST node built twice");
        }
        let result = match node {
            Expression::Literal(literal) => self.visit_literal(literal, scope),
            Expression::Struct(struct_) => self.visit_struct_literal(struct_, scope)?,
            Expression::ListLiteral(list) => self.visit_list_literal(list, scope)?,
            Expression::Dot(dot) => self.visit_dot(dot, scope)?,
            Expression::Bracket(bracket) => self.visit_bracket(bracket, scope)?,
            Expression::FieldAccess(access) => {
                self.visit_field_access(access, Self::dot_source(scope))?
            }
            Expression::StructProjection(projection) => {
                let source = Self::dot_source(scope);
                self.struct_projection(projection, source, scope)?
            }
            Expression::ValueProjection(projection) => {
                let source = Self::dot_source(scope);
                self.value_projection(projection, source, scope)?
            }
            Expression::BinaryExpr(binary) => self.visit_binary_expr(binary, scope)?,
            Expression::UnaryExpr(unary) => self.visit_unary_expr(unary, scope)?,
            Expression::Call(call) => self.visit_call(call, scope)?,
            Expression::NameRef(name_ref) => self.visit_name_ref(name_ref, scope)?,
            Expression::Pipe(pipe) => self.visit_pipe(pipe, scope)?,
            Expression::Coalesce(coalesce) => self.visit_coalesce(coalesce, scope)?,
            Expression::AssertPresent(assert_present) => {
                self.visit_assert_present(assert_present, scope)?
            }
            Expression::Cast(cast) => self.visit_cast(cast, scope)?,
            Expression::Slice(slice) => self.visit_slice(slice, scope)?,
            Expression::Lambda(lambda) => {
                return Err(annotation_error(
                    format!(
                        "'{} =>' takes the place of recurse's step only",
                        lambda.binder.name
                    ),
                    lambda.binder.span,
                ))
            }
        };
        Ok(self.record(node, result))
    }

    /// Record `result` as the node of `node`. First span wins: a node shared
    /// by a wrapper (`x.(e)` returns e's node) keeps the inner span, and a
    /// sibling ref keeps its definition's.
    fn record(&mut self, node: &Expression, result: NodeId) -> NodeId {
        self.set_default_span(result, Self::own_span(node));
        // A synthesized node is never recorded.
        if node.id() != AstId::SYNTHETIC {
            self.built.insert(node.id(), result);
        }
        result
    }

    /// The query text of `node` itself: a bracket or projection step is its
    /// own `[...]`, `.{...}` or `.(...)`, not its input.
    fn own_span(node: &Expression) -> Span {
        match node {
            Expression::Bracket(bracket) => bracket.suffix_span,
            Expression::Slice(slice) => slice.suffix_span,
            Expression::StructProjection(projection) => projection.suffix_span,
            Expression::ValueProjection(projection) => projection.suffix_span,
            other => other.span(),
        }
    }

    /// A literal is one value, lifted to the context `K` with zip depth 0:
    /// the same value in every row.
    fn visit_literal(&mut self, node: &ast::Literal, scope: &Scope) -> NodeId {
        let (output_type, value) = match node.form {
            LiteralForm::Bool => (NqlType::new(Kind::bool(), false), node.value.clone()),
            LiteralForm::Int | LiteralForm::Float | LiteralForm::Text => {
                self.type_catalog.literal(node.form, &node.value)
            }
        };
        let literal = self.add_node(NodeKind::Literal { value }, output_type);
        if let Some(exact) = node.exact {
            self.plan.written.insert(literal, exact);
        }
        self.set_default_span(literal, node.span);
        self.lift_to_context(literal, 0, scope.context(), node.span)
    }

    /// `source.body` (docs/language/steps.md): `body` is built once per
    /// immediate element of `source`, one axis past the context `K` when
    /// `source` is a list there, or once per row of `K` when it is one value.
    /// Its first step applies to that element, which the dot binds to `it`:
    /// `.f` is `it.f`. The dot gives no other names, so a step sees only the
    /// names of the element it is applied to.
    fn visit_dot(&mut self, node: &ast::Dot, scope: &Scope) -> Result<NodeId, NqlError> {
        if let Some(named) = self.visit_package_type(node, scope)? {
            return Ok(named);
        }
        let source = self.visit(&node.source, scope)?;
        let context_depth = scope.context().cardinality().len();
        let is_list = list_depth(self.ty(source)) > context_depth;
        let depth = context_depth + usize::from(is_list);
        // A step on one dynamic value looks inside it; a path of fields does
        // so by itself.
        if self.is_one_dynamic(source, scope) && !is_field_path(&node.body) {
            let elements = self.dynamic_elements(source, node.source.span());
            let value = self.visit_dot_body(node, scope, elements, context_depth + 1)?;
            return Ok(self.dynamic_collect(source, value, node.span));
        }
        self.visit_dot_body(node, scope, source, depth)
            .map_err(|error| self.read_of_sibling(node, scope, source, error))
    }

    /// `error`, saying where a step reads a field of one written before it
    /// in the struct, which hides whatever else has its name, what that is.
    fn read_of_sibling(
        &self,
        node: &ast::Dot,
        scope: &Scope,
        source: NodeId,
        error: NqlError,
    ) -> NqlError {
        let (Expression::NameRef(name), Expression::FieldAccess(field)) =
            (&*node.source, &*node.body)
        else {
            return error;
        };
        if error.span != field.span || !is_sibling(&self.plan, scope, &name.name) {
            return error;
        }
        let depth = scope.context().cardinality().len();
        let message = format!(
            "'{}' is {} here, the field written before it; it has no field '{}'",
            name.name,
            type_syntax(strip(self.ty(source), depth)),
            field.name
        );
        annotation_error(message, field.span)
    }

    /// `message`, saying where `operand` is a field written before it in the
    /// struct that it is that.
    fn of_sibling(&self, message: &str, operand: &Expression, scope: &Scope) -> String {
        match operand {
            Expression::NameRef(name) if is_sibling(&self.plan, scope, &name.name) => {
                format!("{message}{}", shadowing(&name.name))
            }
            _ => message.to_string(),
        }
    }

    fn visit_dot_body(
        &mut self,
        node: &ast::Dot,
        scope: &Scope,
        source: NodeId,
        depth: usize,
    ) -> Result<NodeId, NqlError> {
        let body_context = Context::new(&self.plan, source, depth);
        let body_scope = scope.enter(
            &self.plan,
            body_context,
            vec![Frame::BoundName(BoundNameFrame::it(source))],
        );
        self.visit(&node.body, &body_scope)
    }

    /// `operand[p]` filters `operand`, which must be a list in each row of the
    /// context `K`: `p` is evaluated once per element, one axis past `K`. In a
    /// dot's body the operand is what the step on its left gives, so `xs.f[p]`
    /// is `xs.(f[p])`.
    fn visit_bracket(&mut self, node: &Bracket, scope: &Scope) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let context_depth = scope.context().cardinality().len();

        // One dynamic value is indexed as the array it may be, and filtered as
        // that array or as one element.
        if self.is_one_dynamic(operand, scope) {
            let mut cardinality = cardinality_of(self.ty(operand));
            cardinality.push(Axis::new(Alignment::minted(Minted::Dynamic), false));
            let items = wrap(dynamic_type(true), &cardinality);
            if self.is_index(node, items, scope) {
                return self.visit_index(node, operand, scope);
            }
            let elements = self.dynamic_elements(operand, node.operand.span());
            let context = Context::new(&self.plan, elements, context_depth + 1);
            let kept = self.filter(node, elements, scope, context)?;
            return Ok(self.dynamic_collect(operand, kept, node.suffix_span));
        }

        // The operand must be a list in each row of `K`.
        if list_depth(self.ty(operand)) <= context_depth {
            let message = "filter requires a list, but what it follows is a single value";
            let message = self.of_sibling(message, &node.operand, scope);
            let error = annotation_error(message, node.operand.span());
            return Err(of_a_projection(error, &node.operand));
        }

        // An int that does not read the element is an index.
        if self.is_index(node, self.ty(operand).clone(), scope) {
            return self.visit_index(node, operand, scope);
        }

        // Build the predicate once per element.
        let predicate_context = Context::new(&self.plan, operand, context_depth + 1);
        self.filter(node, operand, scope, predicate_context)
    }

    /// Whether `[e]` is an index of a list of type `ty`: `e`, built once per
    /// element as a filter's predicate is, is an int that reads nothing of the
    /// element. The builder is left as it was.
    fn is_index(&mut self, node: &Bracket, ty: NqlType, scope: &Scope) -> bool {
        if node.binder.is_some() {
            return false;
        }
        // Named queries number their nodes each from the start.
        let key = (self.expanding.last().cloned(), node.id);
        if let Some(known) = self.indexes.get(&key) {
            return *known;
        }
        let depth = scope.context().cardinality().len();
        let checkpoint = self.checkpoint();

        // The elements are a placeholder's, so that a read of them is told
        // from a read of the whole list, which `e` may name.
        let elements = self.add_node(NodeKind::Placeholder, ty);
        let context = Context::new(&self.plan, elements, depth + 1);
        let element_scope = self.element_scope(elements, scope, context, None);
        let is_index = match self.visit(&node.expr, &element_scope) {
            Ok(value) => {
                let ty = self.ty(value);
                list_depth(ty) == depth + 1
                    && element_kind(ty).as_primitive().is_some_and(is_int)
                    && !reads(&self.plan, value, elements)
            }
            Err(_) => false,
        };

        self.restore(checkpoint);
        self.indexes.insert(key, is_index);
        is_index
    }

    /// What a trial build may change, to put back with `restore`.
    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            nodes: self.plan.len(),
            built: self.built.clone(),
            spans: self.spans.clone(),
            field_accesses: self.field_accesses.clone(),
            input_scan: self.input_scan,
            queries: self.queries.clone(),
        }
    }

    /// Forgets all that was built since `checkpoint`: the nodes, and every
    /// record of one.
    fn restore(&mut self, checkpoint: Checkpoint) {
        self.plan.truncate(checkpoint.nodes);
        self.built = checkpoint.built;
        self.spans = checkpoint.spans;
        self.field_accesses = checkpoint.field_accesses;
        self.input_scan = checkpoint.input_scan;
        self.queries = checkpoint.queries;
    }

    /// `operand[i]`: per row of the context `K`, the element of the list at
    /// `i`, counting from the end where `i` is negative, or null past either
    /// end. `i` is evaluated once per row of `K`.
    fn visit_index(
        &mut self,
        node: &Bracket,
        operand: NodeId,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let index = self.visit(&node.expr, scope)?;
        let context: Cardinality = scope.context().cardinality().to_vec();
        let depth = context.len();
        let operand_type = self.ty(operand).clone();
        // The element picked leaves the rows of its list, so its lists get
        // fresh alignments, as `single`'s do.
        // Of one dynamic value, what is picked is dynamic.
        let mut element = if list_depth(&operand_type) == depth {
            dynamic_type(true)
        } else {
            with_fresh_first_lists(strip(&operand_type, depth + 1), Minted::Picked)
        };
        element.optional = true;
        Ok(self.add_node(
            NodeKind::Apply {
                operation: Operation::Index,
                arguments: vec![operand, index],
                depth,
            },
            wrap(element, &context),
        ))
    }

    /// `operand[from:to]`: per row of the context `K`, the elements of the
    /// list from `from` up to `to`, as Python's slice reads the bounds. The
    /// list gets a fresh alignment, as a filtered one does.
    fn visit_slice(&mut self, node: &ast::Slice, scope: &Scope) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let depth = scope.context().cardinality().len();
        let one_dynamic = self.is_one_dynamic(operand, scope);
        if list_depth(self.ty(operand)) <= depth && !one_dynamic {
            let message = "a slice requires a list, but what it follows is a single value";
            let message = self.of_sibling(message, &node.operand, scope);
            let error = annotation_error(message, node.operand.span());
            return Err(of_a_projection(error, &node.operand));
        }

        // The bounds, one value per row of `K` each.
        let mut arguments = vec![operand];
        let mut optional_bound = false;
        for bound in [&node.from, &node.to].into_iter().flatten() {
            let value = self.visit(bound, scope)?;
            let ty = self.ty(value);
            if list_depth(ty) != depth || !element_kind(ty).as_primitive().is_some_and(is_int) {
                return Err(annotation_error(
                    "a slice bound must be an int",
                    bound.span(),
                ));
            }
            optional_bound |= element_of(ty).optional;
            arguments.push(value);
        }

        // A slice of one dynamic value is dynamic: null where it is no array.
        let (element, cardinality) = if one_dynamic {
            (dynamic_type(true), cardinality_of(self.ty(operand)))
        } else {
            let mut cardinality = cardinality_of(self.ty(operand));
            let optional = cardinality[depth].optional || optional_bound;
            cardinality[depth] = Axis::new(Alignment::minted(Minted::Rows), optional);
            (element_of(self.ty(operand)).clone(), cardinality)
        };
        Ok(self.add_node(
            NodeKind::Apply {
                operation: Operation::Slice {
                    from: node.from.is_some(),
                    to: node.to.is_some(),
                },
                arguments,
                depth,
            },
            wrap(element, &cardinality),
        ))
    }

    /// The source of the dot whose body is being built in `scope`, which the
    /// step written with that dot is applied to: in `x.a[p].b`, the value of
    /// `x` for `.a`. `visit_dot` binds it to `it` in the frame it pushes
    /// last, and nothing is pushed between a dot and its step.
    fn dot_source(scope: &Scope) -> NodeId {
        match scope.last_frame() {
            Frame::BoundName(bound) if bound.bound_name == IT => bound.input,
            _ => panic!("a step outside a dot's body"),
        }
    }

    /// The step `.name` applied to `obj`.
    fn visit_field_access(
        &mut self,
        node: &ast::FieldAccess,
        obj: NodeId,
    ) -> Result<NodeId, NqlError> {
        if is_dynamic(self.ty(obj)) {
            return Ok(self.field_access(obj, &node.name));
        }
        let Some(obj_struct) = element_kind(self.ty(obj)).as_struct() else {
            let note = format!(
                "'.{}' is read from a {}",
                node.name,
                type_syntax(self.ty(obj))
            );
            return Err(
                annotation_error("cannot access field on non-struct type", node.span)
                    .with_note(note),
            );
        };
        if !obj_struct.has_field(&node.name) && obj_struct.link(&node.name).is_none() {
            let links = obj_struct.links.iter().flat_map(|links| links.all());
            let names = obj_struct
                .fields
                .iter()
                .map(|field| field.name.clone())
                .chain(links.map(|link| link.name.clone()))
                .collect();
            return Err(annotation_error(
                format!("no field {}", py_repr_str(&node.name)),
                node.span,
            )
            .with_names(names));
        }
        Ok(self.field_access(obj, &node.name))
    }

    /// The read of field `field_name` of `producer`'s element: one node per
    /// producer and field, however the query reads it (a name, `it.f`, `.f`,
    /// `*`).
    fn field_access(&mut self, producer: NodeId, field_name: &str) -> NodeId {
        let key = (producer, field_name.to_string());
        if let Some(existing) = self.field_accesses.get(&key) {
            return *existing;
        }
        if is_dynamic(self.ty(producer)) {
            let access = self.dynamic_field(producer, field_name);
            self.field_accesses.insert(key, access);
            return access;
        }
        let producer_type = self.ty(producer);
        let producer_struct = struct_element(producer_type);
        // A stored field first, then a link.
        let access = match producer_struct.field(field_name) {
            Some(field) => {
                let output_type = effective_field_type(&field.ty, producer_type);
                self.add_node(
                    NodeKind::FieldAccess {
                        producer,
                        field_name: field_name.to_string(),
                    },
                    output_type,
                )
            }
            None => {
                let link = producer_struct
                    .link(field_name)
                    .unwrap_or_else(|| panic!("no field {field_name:?}"));
                self.link_read(producer, link)
            }
        };
        self.field_accesses.insert(key, access);
        access
    }

    fn link_read(&mut self, producer: NodeId, link: Arc<LinkDef>) -> NodeId {
        let output_type = link_read_type(&link, self.ty(producer));
        self.add_node(
            NodeKind::Link {
                producer,
                link,
                request: Request::default(),
            },
            output_type,
        )
    }

    /// `left op right`: a call of the scalar function the catalog has for the
    /// symbol, with two arguments.
    fn visit_binary_expr(
        &mut self,
        node: &ast::BinaryExpr,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let function = self.operator(&node.op, 2, node.span)?;
        self.call(function, &[&node.left, &node.right], &[], scope, node.span)
    }

    /// `op operand`: a call of the scalar function the catalog has for the
    /// symbol, with one argument.
    fn visit_unary_expr(
        &mut self,
        node: &ast::UnaryExpr,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let function = self.operator(&node.op, 1, node.span)?;
        self.call(function, &[&node.operand], &[], scope, node.span)
    }

    /// The scalar function the catalog has for an operator's symbol or
    /// keyword, with a signature for `arity` operands (`-` has both).
    fn operator(
        &self,
        symbol: &str,
        arity: usize,
        span: Span,
    ) -> Result<Arc<ScalarFunction>, NqlError> {
        let kind = if arity == 1 {
            "unary operator"
        } else {
            "operator"
        };
        let unknown = || annotation_error(format!("unknown {kind} {}", py_repr_str(symbol)), span);
        let function = self
            .functions
            .function(symbol)
            .and_then(Function::as_scalar)
            .ok_or_else(unknown)?;
        let takes_arity = function
            .signatures
            .iter()
            .any(|signature| signature.parameters.len() == arity);
        if !takes_arity {
            return Err(unknown());
        }
        Ok(function)
    }

    /// `x ?? fallback` (docs/language/resolving-optional-values.md): it
    /// resolves the outermost `?` of `x` going inward from the context `K`,
    /// the value per row of `K` or, on a list that is not optional, the first
    /// optional level inside it. The fallback is one value per row of `K`,
    /// lifted to each value resolved, and has the element type of `x`, or one
    /// side's element converts to the other's by a conversion declared
    /// implicit, and that side is cast. The result is optional where the
    /// fallback is.
    fn visit_coalesce(&mut self, node: &ast::Coalesce, scope: &Scope) -> Result<NodeId, NqlError> {
        let mut value = self.visit(&node.value, scope)?;
        let mut fallback = self.visit(&node.fallback, scope)?;
        let value_type = self.ty(value).clone();
        let fallback_type = self.ty(fallback).clone();
        let depth = scope.context().cardinality().len();

        // Every type converts to `dynamic`: a fallback as one value per row of
        // `K`, a value element by element.
        let is_type = |ty: &NqlType| element_kind(ty).as_primitive().is_some_and(|p| p.is_type());
        if is_dynamic(&value_type) && !is_dynamic(&fallback_type) && !is_type(&fallback_type) {
            let optional = strip(&fallback_type, depth).optional;
            fallback = self.dynamic_cast(
                fallback,
                dynamic_type(optional),
                false,
                depth,
                node.fallback.span(),
            );
        }
        if is_dynamic(&fallback_type) && !is_dynamic(&value_type) && !is_type(&value_type) {
            let levels = list_depth(&value_type);
            let element = dynamic_type(element_of(&value_type).optional);
            value = self.dynamic_cast(value, element, false, levels, node.value.span());
        }
        let value_type = self.ty(value).clone();
        let fallback_type = self.ty(fallback).clone();

        // The level resolved: the outermost optional one from `K` inward.
        let Some(resolved_depth) = outermost_optional_depth(&value_type, depth) else {
            return Err(annotation_error(
                "'??' needs an optional value on its left",
                node.value.span(),
            ));
        };

        let mismatch = || {
            annotation_error(
                "'??' fallback must have the type of the optional value on its left",
                node.fallback.span(),
            )
        };
        let value_is_one_per_row = list_depth(&value_type) == depth;
        let resolved_is_list = list_depth(&value_type) > resolved_depth;
        let fallback_is_list = list_depth(&fallback_type) > depth;

        // A list fallback never matches one value per row; with a list value,
        // or for a list's elements, the result would need a fresh alignment or
        // a pairing, not implemented yet.
        if fallback_is_list {
            if value_is_one_per_row {
                return Err(mismatch());
            }
            return Err(unsupported_error(
                "'??' on lists is not supported yet",
                node.span,
            ));
        }

        // A value resolved that is a list never matches one value.
        if resolved_is_list {
            return Err(mismatch());
        }

        // The element: the same on both sides, or both converted to their
        // common type.
        let element_type = |ty: &NqlType| NqlType::new(element_kind(ty).clone(), false);
        if !same_kind(element_kind(&value_type), element_kind(&fallback_type)) {
            // A constant fallback takes the value's type.
            if let Some(target) = element_kind(&value_type).as_primitive() {
                fallback = self.retype_constant(fallback, target, node.fallback.span())?;
            }
            let sides = [element_type(&value_type), element_type(self.ty(fallback))];
            let Some(common) = unified(&sides, Minted::Literal) else {
                let [a, b] = sides.map(|side| side.kind.as_primitive().cloned());
                return Err(match (a, b) {
                    (Some(a), Some(b)) if !(is_reference(&a) && is_reference(&b)) => {
                        annotation_error(
                            format!(
                                "{} and {} have no common type; cast one of them",
                                a.qualified_name(),
                                b.qualified_name()
                            ),
                            node.fallback.span(),
                        )
                    }
                    _ => mismatch(),
                });
            };
            value = self.coerce(value, &common, depth, node.value.span());
            fallback = self.coerce(fallback, &common, depth, node.fallback.span());
        }
        let value_type = self.ty(value).clone();

        // The fallback, one value per row of `K`, lifted to each value
        // resolved.
        let fallback = self.lift_operand(fallback, value, node.fallback.span());
        let mut kind = element_kind(self.ty(fallback)).clone();
        // Links stay only where both sides are the same record.
        if let Kind::Struct(s) = &mut kind {
            let shared = element_kind(&value_type)
                .as_struct()
                .is_some_and(|other| s.shares_links(other));
            if !shared {
                s.name = None;
                s.links = None;
            }
        }
        let element = NqlType::new(kind, element_of(&fallback_type).optional);
        let output_type = wrap(element, &cardinality_of(&value_type));
        Ok(self.add_node(NodeKind::Coalesce { value, fallback }, output_type))
    }

    /// `x!`: `x` with its outermost `?` going inward from the context `K` made
    /// present: the value per row of `K` or, on a list that is not optional,
    /// the first optional level inside it.
    fn visit_assert_present(
        &mut self,
        node: &ast::AssertPresent,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let depth = scope.context().cardinality().len();
        let Some(resolved_depth) = outermost_optional_depth(self.ty(operand), depth) else {
            return Err(annotation_error(
                "'!' needs an optional value",
                node.operand.span(),
            ));
        };
        Ok(self.cast_present(operand, resolved_depth, node.span))
    }

    /// `x::T` and `x::?T`: the value of `x` per row of the context `K`,
    /// converted to the type `T` names, which is found while the plan is
    /// built. `T` names the whole value: one list level per list level of the
    /// value past `K`, and each level is optional where `T` says (`::?` makes
    /// the outermost one optional). A level that may be null in the value and
    /// is not optional in `T` fails the value when it is null. The output keeps
    /// the value's axes and is optional where `T` is.
    fn visit_cast(&mut self, node: &ast::Cast, scope: &Scope) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let outer = std::mem::replace(&mut self.in_target, true);
        let target_lqp = self.visit(&node.target, scope);
        self.in_target = outer;
        let target_lqp = target_lqp?;
        let target = type_of_target(
            &self.plan,
            target_lqp,
            scope,
            self.catalog,
            node.target.span(),
        )?;

        if let Some(cast) = self.cast_dynamic_or_struct(node, operand, &target, scope)? {
            return Ok(cast);
        }

        // A float literal cast to a decimal is read as written, not by way of
        // the float nearest to it.
        if let Some(constant) = self.exact_constant(operand, &target) {
            let rows = constant_rows(&self.plan, operand);
            let (ty, value) = constant;
            return Ok(self.constant(value, ty, rows, node.span));
        }

        // The target's levels: one per list level of the value, then the
        // element.
        let depth = scope.context().cardinality().len();
        let operand_type = self.ty(operand).clone();
        let operand_axes = cardinality_of(&operand_type);
        let value_axes = &operand_axes[depth..];
        let mut target_levels: Vec<&TypeValue> = vec![&target];
        while let TypeKind::List(item) = &target_levels[target_levels.len() - 1].kind {
            target_levels.push(item);
        }
        let target_list_levels = target_levels.len() - 1;
        if target_list_levels != value_axes.len() {
            let plural = if target_list_levels == 1 { "" } else { "s" };
            return Err(annotation_error(
                format!(
                    "the cast's target has {target_list_levels} list level{plural}, \
                     but the value has {}",
                    value_axes.len()
                ),
                node.target.span(),
            ));
        }

        // A struct has no conversion.
        let source = element_kind(&operand_type);
        let TypeKind::Primitive(target_element) = &target_levels[target_list_levels].kind else {
            panic!("the last level of a type is a primitive");
        };
        let Some(source) = source.as_primitive() else {
            return Err(annotation_error(
                format!("cannot cast a struct to {}", target_element.name()),
                node.span,
            ));
        };

        // The element: kept, or converted as the type catalog declares.
        let mut conversion: Option<Conversion> = None;
        if source != target_element {
            let Some(declared) = self.type_catalog.conversion(source, target_element) else {
                return Err(annotation_error(
                    format!(
                        "no conversion from {} to {}",
                        source.name(),
                        target_element.name()
                    ),
                    node.span,
                ));
            };
            conversion = Some(declared);
        }

        // The output: the value's axes, optional where the target is, `::?`
        // making the outermost level optional.
        let mut optional_levels: Vec<bool> =
            target_levels.iter().map(|level| level.optional).collect();
        if node.cast_if {
            optional_levels[0] = true;
        }
        let mut output_axes = operand_axes[..depth].to_vec();
        output_axes.extend(
            value_axes
                .iter()
                .zip(&optional_levels)
                .map(|(axis, optional)| Axis::new(axis.alignment.clone(), *optional)),
        );
        let output_element =
            NqlType::primitive(target_element, optional_levels[target_list_levels]);
        let output_type = wrap(output_element, &output_axes);
        Ok(self.add_node(
            NodeKind::Cast {
                operand,
                conversion,
                cast_if: node.cast_if,
                depth,
            },
            output_type,
        ))
    }

    /// A struct literal is one struct per row of its context K (`()` outside
    /// any). It binds nothing: `it` and every other name in it resolve as
    /// around it, and `*` expands the fields of the value bound around it.
    fn visit_struct_literal(
        &mut self,
        node: &ast::Struct,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        if let Some(binder) = &node.binder {
            return Err(annotation_error(
                "a struct literal takes no binder",
                binder.span,
            ));
        }
        let (struct_node, _) = self.visit_struct(&node.fields, scope, node.span)?;
        Ok(struct_node)
    }

    /// `[e1, e2, ...]` is one list per row of its context `K`: each element is
    /// evaluated in `K`, and the list mints a fresh alignment. The elements
    /// have the same type apart from `?`, and the list's element is optional
    /// wherever one of them is (docs/language/lists.md).
    fn visit_list_literal(
        &mut self,
        node: &ast::ListLiteral,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        if node.elements.is_empty() {
            return Err(annotation_error("'[]' has no element type", node.span));
        }
        let mut elements = Vec::with_capacity(node.elements.len());
        for element in &node.elements {
            elements.push(self.visit(element, scope)?);
        }

        // The elements' types past `K` have a common type.
        let context = scope.context().cardinality();
        self.common_elements(node, context, &mut elements)?;
        let element_types: Vec<NqlType> = elements
            .iter()
            .map(|element| relative_field_type(self.ty(*element), context))
            .collect();
        let Some(common) = common_type(&element_types, Minted::Literal) else {
            return Err(annotation_error(
                "the list literal's elements have different types",
                node.span,
            ));
        };

        // One list per row of `K`, holding their common type.
        let mut cardinality: Cardinality = context.to_vec();
        cardinality.push(Axis::new(Alignment::minted(Minted::Literal), false));
        let depth = context.len();
        Ok(self.add_node(
            NodeKind::ListLiteral { elements, depth },
            wrap(common, &cardinality),
        ))
    }

    /// A name is paired with the rows of the context of the frame it resolves
    /// in, and broadcast over the rest of the current context `K`
    /// (docs/implementation/lifts.md). Its value, stored at cardinality `c` in
    /// a frame whose context has length `d`, is at `K` followed by `c[d:]`
    /// here; when `d` is shorter than `K` it is lifted with zip depth `d`.
    fn visit_name_ref(&mut self, node: &ast::NameRef, scope: &Scope) -> Result<NodeId, NqlError> {
        // In a cast's target a type's name is the type, whatever else has the
        // name: tables have columns called `date` and `text`.
        let named = self
            .in_target
            .then(|| self.type_catalog.named(&node.name))
            .flatten();
        let resolved = match named {
            Some(primitive) => Some((Resolution::Type(primitive), 0)),
            None => resolve(
                &self.plan,
                self.catalog,
                self.type_catalog,
                scope,
                &node.name,
            ),
        };
        let Some((resolution, zip_depth)) = resolved else {
            if node.name == IT {
                // `resolve` finds `it` only in the innermost bound-name frame,
                // and only when that frame binds `it`. If such a frame
                // encloses the name, its binder has another name, which takes
                // the place of `it`.
                if let Some(binder_name) = innermost_bound_name(scope) {
                    return Err(annotation_error(
                        format!(
                            "'it' is not bound here: the binder {} takes its place",
                            py_repr_str(&binder_name)
                        ),
                        node.span,
                    ));
                }
            }
            return Err(annotation_error(
                format!("name {} not in scope", py_repr_str(&node.name)),
                node.span,
            )
            .with_names(visible_names(&self.plan, self.catalog, scope)));
        };
        // The value where it is stored, lifted to the current context.
        let stored = match resolution {
            Resolution::InputField {
                producer,
                field_name,
            } => self.field_access(producer, &field_name),
            Resolution::Node(node) => node,
            Resolution::Type(primitive) => self.type_literal(&primitive),
            Resolution::Table(name) => match self.catalog.get_query(&name) {
                Some(query) => self.named_query(&name, query.clone(), node.span)?,
                None => self.scan(&name),
            },
        };
        assert!(zip_depth <= scope.context().cardinality().len());
        assert!(zip_depth <= list_depth(self.ty(stored)));
        self.set_default_span(stored, node.span);
        Ok(self.lift_to_context(stored, zip_depth, scope.context(), node.span))
    }

    /// The type the name of `primitive` names.
    fn type_literal(&mut self, primitive: &PrimitiveType) -> NodeId {
        let value = TypeValue {
            kind: TypeKind::Primitive(primitive.clone()),
            optional: false,
        };
        self.add_node(
            NodeKind::Literal {
                value: Value::Type(Arc::new(value)),
            },
            NqlType::new(PrimitiveType::type_(), false),
        )
    }

    /// `stored`, the value of a name or literal, read in `context`: zipped
    /// with the first `zip_depth` axes of the context and broadcast over the
    /// rest; the lift's source is `span`. When `zip_depth` is the whole
    /// context, the value is already at the context and is returned unchanged.
    fn lift_to_context(
        &mut self,
        stored: NodeId,
        zip_depth: usize,
        context: &Context,
        span: Span,
    ) -> NodeId {
        if zip_depth == context.cardinality().len() {
            return stored;
        }
        let input = context.input.expect("a context with axes has an input");
        self.lift(stored, input, zip_depth, context.depth, span)
    }

    /// `operand`, a float literal or arithmetic on one, at the decimal type
    /// `target` names, when that holds it.
    fn exact_constant(
        &self,
        operand: NodeId,
        target: &TypeValue,
    ) -> Option<(PrimitiveType, Value)> {
        let TypeKind::Primitive(target_element) = &target.kind else {
            return None;
        };
        let decimal = matches!(target_element.domain(), Domain::Decimal { .. });
        if !decimal || target.optional {
            return None;
        }
        let constant = constant_of(&self.plan, operand)?;
        if !matches!(constant, Constant::Number { point: true, .. }) {
            return None;
        }
        let found = retyped(&constant, target_element, false).ok().flatten()?;
        (found.0 == *target_element).then_some(found)
    }

    /// A constant taken at the type `ty`: its literal `value` there, in the
    /// rows it was in (`derive::constant_rows`).
    fn constant(
        &mut self,
        value: Value,
        ty: PrimitiveType,
        rows: Option<(NodeId, usize)>,
        span: Span,
    ) -> NodeId {
        let literal = self.add_node(NodeKind::Literal { value }, NqlType::new(ty, false));
        self.set_span(literal, span);
        let Some((donor, depth)) = rows else {
            return literal;
        };
        self.lift(literal, donor, 0, depth, span)
    }

    /// `operand`, converted to `target` where its element is another type,
    /// which converts to it implicitly.
    fn cast_to(&mut self, operand: NodeId, target: &PrimitiveType, span: Span) -> NodeId {
        let source = element_kind(self.ty(operand)).clone();
        if source.is_primitive(target) {
            return operand;
        }
        let conversion = self
            .type_catalog
            .conversion(source.as_primitive().expect("a primitive"), target)
            .expect("an implicit conversion");
        self.cast(operand, &conversion, span)
    }

    /// The constant `node` at the type `other`, when that holds it; else
    /// `node`.
    fn retype_constant(
        &mut self,
        node: NodeId,
        other: &PrimitiveType,
        span: Span,
    ) -> Result<NodeId, NqlError> {
        // The reference's numbers convert as declared.
        let numeric = matches!(other.qualified_name(), "int" | "float");
        if numeric || element_kind(self.ty(node)).is_primitive(other) {
            return Ok(node);
        }
        let Some(constant) = constant_of(&self.plan, node) else {
            return Ok(node);
        };
        let rows = constant_rows(&self.plan, node);
        let retyped =
            retyped(&constant, other, true).map_err(|message| annotation_error(message, span))?;
        Ok(match retyped {
            Some((ty, value)) => self.constant(value, ty, rows, span),
            None => node,
        })
    }

    /// The elements of a list literal at their one common type (`unified`):
    /// constants take the others' type, then all convert to it.
    fn common_elements(
        &mut self,
        node: &ast::ListLiteral,
        context: &[Axis],
        elements: &mut [NodeId],
    ) -> Result<(), NqlError> {
        let types = |builder: &Builder, elements: &[NodeId]| -> Vec<NqlType> {
            elements
                .iter()
                .map(|element| relative_field_type(builder.ty(*element), context))
                .collect()
        };
        let before = types(self, elements);
        if common_type(&before, Minted::Literal).is_some() {
            return Ok(());
        }
        let others: Vec<NqlType> = elements
            .iter()
            .zip(&before)
            .filter(|(element, _)| constant_of(&self.plan, **element).is_none())
            .map(|(_, ty)| ty.clone())
            .collect();
        // Constants alone, or others without a common type, leave the
        // constants as they are.
        let target = (!others.is_empty())
            .then(|| unified(&others, Minted::Literal))
            .flatten();
        if let Some(target) = target.and_then(|t| t.kind.as_primitive().cloned()) {
            for (element, ast) in elements.iter_mut().zip(&node.elements) {
                *element = self.retype_constant(*element, &target, ast.span())?;
            }
        }
        let after = types(self, elements);
        let Some(common) = unified(&after, Minted::Literal) else {
            let mut names: Vec<&str> = after
                .iter()
                .filter_map(|ty| ty.kind.as_primitive())
                .map(PrimitiveType::qualified_name)
                .collect();
            let primitives = names.len() == after.len();
            let reference = after
                .iter()
                .filter_map(|ty| ty.kind.as_primitive())
                .all(is_reference);
            names.dedup();
            let message = if primitives && !reference {
                format!(
                    "{} have no common type; cast one of them",
                    names.join(" and ")
                )
            } else {
                "the list literal's elements have different types".to_string()
            };
            return Err(annotation_error(message, node.span));
        };
        for (element, ast) in elements.iter_mut().zip(&node.elements) {
            let ty = relative_field_type(self.ty(*element), context);
            if !same_type_with(&ty, &common, false, false) {
                *element = self.coerce(*element, &common, context.len(), ast.span());
            }
        }
        Ok(())
    }

    /// `node`, converted where its type past the first `depth` axes is not
    /// `common`'s under its list levels: a primitive by its conversion, a
    /// struct field by field.
    fn coerce(&mut self, node: NodeId, common: &NqlType, depth: usize, span: Span) -> NodeId {
        let ty = self.ty(node);
        let source = strip(ty, depth).clone();
        let element = element_of(common).clone();
        let target = with_element(&source, &element);
        if same_type_with(&source, &target, true, true) {
            return node;
        }
        if let (Some(_), Some(target)) = (
            element_kind(&source).as_primitive(),
            element_kind(&target).as_primitive(),
        ) {
            return self.cast_to(node, target, span);
        }
        let axes = cardinality_of(ty);
        let output_type = wrap(target, &axes[..depth]);
        let cast = self.add_node(
            NodeKind::Cast {
                operand: node,
                conversion: None,
                cast_if: false,
                depth,
            },
            output_type,
        );
        self.set_span(cast, span);
        cast
    }

    /// `operand` converted by `conversion`, an implicit cast whose source is
    /// `span`, the operand as the query writes it at this use. The cast keeps
    /// the operand's axes, and its element is optional where the operand's is.
    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId {
        let operand_type = self.ty(operand);
        let element = NqlType::new(conversion.target.clone(), element_of(operand_type).optional);
        let cardinality = cardinality_of(operand_type);
        let cast = self.add_node(
            NodeKind::Cast {
                operand,
                conversion: Some(conversion.clone()),
                cast_if: false,
                depth: cardinality.len(),
            },
            wrap(element, &cardinality),
        );
        self.set_span(cast, span);
        cast
    }

    /// `operand` with the value `depth` levels in made present, which `x!` is:
    /// a cast without a conversion, whose source is `span`.
    fn cast_present(&mut self, operand: NodeId, depth: usize, span: Span) -> NodeId {
        let output_type = present_at(self.ty(operand), depth);
        let cast = self.add_node(
            NodeKind::Cast {
                operand,
                conversion: None,
                cast_if: false,
                depth,
            },
            output_type,
        );
        self.set_span(cast, span);
        cast
    }

    /// `producer` lifted to `donor` when it is shorter: it is one value per row
    /// of the context, so it is zipped with all its axes.
    fn lift_operand(&mut self, producer: NodeId, donor: NodeId, span: Span) -> NodeId {
        let producer_depth = list_depth(self.ty(producer));
        let donor_depth = list_depth(self.ty(donor));
        if producer_depth >= donor_depth {
            return producer;
        }
        self.lift(producer, donor, producer_depth, donor_depth, span)
    }

    /// `producer` zipped with the first `zip_depth` axes of `donor` and
    /// broadcast over the rest of its first `depth`; its source is `span`.
    fn lift(
        &mut self,
        producer: NodeId,
        donor: NodeId,
        zip_depth: usize,
        depth: usize,
        span: Span,
    ) -> NodeId {
        let producer_type = self.ty(producer);
        let mut output_cardinality = cardinality_of(self.ty(donor));
        output_cardinality.truncate(depth);
        output_cardinality.extend(cardinality_of(producer_type).split_off(zip_depth));
        // A lift repeats values: the element is optional where the producer's
        // is.
        let output_type = wrap(element_of(producer_type).clone(), &output_cardinality);
        let lift = self.add_node(
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
                depth,
            },
            output_type,
        );
        self.set_span(lift, span);
        lift
    }

    /// A call resolves its name before its arguments, so the first unknown
    /// function in source order is reported. An operator spelled as a keyword
    /// is reached only as an operator: `and(a, b)` calls no function.
    fn visit_call(&mut self, node: &ast::Call, scope: &Scope) -> Result<NodeId, NqlError> {
        let unknown = || {
            annotation_error(
                format!("unknown function {}", py_repr_str(&node.name)),
                node.span,
            )
        };
        if ["and", "or", "not"].contains(&node.name.as_str()) {
            return Err(unknown());
        }
        if node.name == "struct" {
            return self.visit_struct_type(node, scope);
        }
        let function = self.functions.function(&node.name).ok_or_else(unknown)?;
        let positional: Vec<&Expression> = node.args.iter().collect();
        self.call(function, &positional, &node.named_args, scope, node.span)
    }

    /// A call of any function, an operator included. The arguments are checked
    /// against the function's parameters (`call_parameters`) before any is
    /// visited. The function then types the call and builds its node
    /// (`Function::build`), asking for each argument when it needs it.
    fn call(
        &mut self,
        function: Arc<dyn Function>,
        positional: &[&Expression],
        named: &[ast::NamedArgument],
        scope: &Scope,
        span: Span,
    ) -> Result<NodeId, NqlError> {
        let parameters = call_parameters(function.as_ref(), positional.len(), named, span)?;
        // The argument the call gives for each parameter, by name.
        let positional_names = parameters
            .iter()
            .filter(|p| p.passed_by == PassedBy::Position)
            .map(|p| p.name.to_string());
        let mut given: HashMap<String, &Expression> =
            positional_names.zip(positional.iter().copied()).collect();
        for argument in named {
            given.insert(argument.name.clone(), &argument.expr);
        }
        let argument_ids: Vec<AstId> = given.values().map(|e| e.id()).collect();
        let name = function.name().to_string();

        let mut call = BuilderCall {
            builder: self,
            parameters,
            given,
            scope,
            span,
            function_spans: HashMap::new(),
            trial: None,
        };
        let result = match function.build(&mut call) {
            Ok(result) => result,
            Err(error) => {
                return Err(self.dynamic_argument_error(&name, positional, named, error, span));
            }
        };

        // Every argument the call gives is built, so its errors are reported
        // and it has a type to show.
        for id in argument_ids {
            assert!(self.built.contains_key(&id), "an argument was not built");
        }
        Ok(result)
    }

    /// The bracket `[p]` over `input`: it filters the immediate elements of
    /// `input`, the last axis of `context`, with `p` evaluated once per row of
    /// `context`.
    fn filter(
        &mut self,
        node: &Bracket,
        input: NodeId,
        scope: &Scope,
        context: Context,
    ) -> Result<NodeId, NqlError> {
        let input_type = self.ty(input).clone();
        let input_cardinality = cardinality_of(&input_type);
        let depth = context.cardinality().len();

        self.record_binder(node.binder.as_ref(), input);
        let predicate_scope = self.element_scope(input, scope, context, node.binder.as_ref());
        let mut predicate = self.visit(&node.expr, &predicate_scope)?;
        // A package's bool filters as `bool` does.
        let element = element_kind(self.ty(predicate)).as_primitive();
        if element.is_some_and(|p| *p.domain() == Domain::Bool && !p.is_bool()) {
            predicate = self.cast_to(predicate, &PrimitiveType::bool(), node.expr.span());
        }
        let predicate_type = self.ty(predicate);
        // The predicate starts with the context's axes; it must be one bool
        // per row of them, not a list per row.
        if list_depth(predicate_type) != depth {
            return Err(annotation_error(
                "a filter's condition is one bool per element, but this is a list of them",
                node.expr.span(),
            ));
        }
        if is_dynamic(predicate_type) {
            return Err(self.dynamic_predicate_error(&node.expr));
        }
        if !element_kind(predicate_type).is_primitive(&PrimitiveType::bool()) {
            return Err(annotation_error(
                "filter predicate must be bool",
                node.expr.span(),
            ));
        }
        // Output cardinality contract is documented on `NodeKind::Filter`.
        // The filter keeps the elements as they are, and the filtered list may
        // be null where the input's is.
        let mut cardinality: Cardinality = input_cardinality[..depth - 1].to_vec();
        cardinality.push(Axis::new(
            Alignment::minted(Minted::Rows),
            input_cardinality[depth - 1].optional,
        ));
        cardinality.extend(input_cardinality[depth..].iter().cloned());
        Ok(self.add_node(
            NodeKind::Filter { input, predicate },
            wrap(element_of(&input_type).clone(), &cardinality),
        ))
    }

    /// `x | e` (docs/language/pipe.md). Both sides are visited in the pipe's
    /// own context, so `x | it` types as `x`. A pipe has no node of its own:
    /// the bound name (`it` or the binder's) in the body is a direct edge to
    /// the input's node.
    fn visit_pipe(&mut self, node: &ast::Pipe, scope: &Scope) -> Result<NodeId, NqlError> {
        let input = self.visit(&node.input, scope)?;
        self.record_binder(node.binder.as_ref(), input);
        let bound_name_frame = BoundNameFrame::bound(input, node.binder.as_ref());
        let body_scope = scope.push(&self.plan, vec![Frame::BoundName(bound_name_frame)]);
        self.visit(&node.body, &body_scope)
    }

    /// The step `.{b => fields}`, which is `.(b => {fields})`: the struct is
    /// built once per element of `input`, the source of the dot whose body it
    /// starts.
    fn struct_projection(
        &mut self,
        node: &StructProjection,
        input: NodeId,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let struct_ = &node.struct_;
        self.projection(
            input,
            scope,
            struct_.binder.as_ref(),
            node.suffix_span,
            |builder, element_scope| {
                let (node, _) =
                    builder.visit_struct(&struct_.fields, element_scope, struct_.span)?;
                Ok(node)
            },
        )
    }

    /// The step `.(b => expr)`, typed like one struct projection field
    /// (docs/language/projection.md): `expr` is built once per element of
    /// `input`, the source of the dot whose body it is.
    fn value_projection(
        &mut self,
        node: &ValueProjection,
        input: NodeId,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        self.projection(
            input,
            scope,
            node.binder.as_ref(),
            node.suffix_span,
            |builder, element_scope| builder.visit(&node.expr, element_scope),
        )
    }

    /// A projection step applied to `input` in `scope`, the body of the dot
    /// whose source is `input`: its value is built by `build_value` once per
    /// row of the context of `scope`, with the element's fields in scope and
    /// the element bound to `binder`, or `it` without one. The projection's
    /// input is that context's input.
    fn projection(
        &mut self,
        input: NodeId,
        scope: &Scope,
        binder: Option<&Binder>,
        span: Span,
        build_value: impl FnOnce(&mut Self, &Scope) -> Result<NodeId, NqlError>,
    ) -> Result<NodeId, NqlError> {
        let context = scope.context().clone();
        let context_input = context
            .input
            .expect("a projection step outside a dot's body");
        let depth = context.depth;
        // Where the element may be null, one optional value per row or a
        // list's optional element, the step skips null: the value is built
        // over `input!`, spanned at the step's own text `span`, and the step
        // gives null where `input` is.
        let skips_null = is_optional_at(self.ty(input), depth);
        let mut element = input;
        if skips_null {
            element = self.cast_present(input, depth, span);
        }
        self.record_binder(binder, element);
        let element_scope = self.element_scope(element, scope, context, binder);
        let value = build_value(self, &element_scope)?;
        let mut output_type = self.ty(value).clone();
        if skips_null {
            output_type = optional_at(&output_type, depth);
        }
        Ok(self.add_node(
            NodeKind::Projection {
                input: context_input,
                value,
                depth,
            },
            output_type,
        ))
    }

    /// The scope of a body evaluated once per element of `input`, per row of
    /// `context`: a value projection's body or a filter predicate. It is
    /// `scope` plus an input frame, which resolves the element's fields, and a
    /// bound-name frame that binds the element to the binder's name, `it`
    /// without one (docs/language/it-and-binders.md).
    fn element_scope(
        &self,
        input: NodeId,
        scope: &Scope,
        context: Context,
        binder: Option<&Binder>,
    ) -> Scope {
        scope.enter(
            &self.plan,
            context,
            vec![
                Frame::Input(InputFrame { input }),
                Frame::BoundName(BoundNameFrame::bound(input, binder)),
            ],
        )
    }

    /// Keep the value a written binder names, so that `type_of(binder)` gives
    /// its type.
    fn record_binder(&mut self, binder: Option<&Binder>, bound: NodeId) {
        if let Some(binder) = binder {
            self.built.insert(binder.id, bound);
        }
    }

    /// A struct, of a struct literal, a projection or a function argument: one
    /// struct per row of the context of `scope`, with a growing output frame in
    /// which each field sees the fields before it. The caller pushes the frames
    /// of what the struct is applied to: for a projection, an input frame for
    /// the element and a `BoundNameFrame` binding it; for a function argument,
    /// input frames and a `BoundNameFrame`; for a struct literal, nothing
    /// (docs/implementation/scope.md). `*` expands the fields of the innermost
    /// bound value, what `it` or the binder names.
    ///
    /// A field's type is its value's type under the context's list levels.
    ///
    /// A struct without fields is one `{}`, lifted to the context as a literal
    /// is. The struct and its lift come from `span`, the struct's.
    ///
    /// Returns the struct's node and, per output field, the span of the field
    /// that produced it.
    fn visit_struct(
        &mut self,
        fields: &[Field],
        scope: &Scope,
        span: Span,
    ) -> Result<(NodeId, HashMap<String, Span>), NqlError> {
        let input_cardinality: Cardinality = scope.context().cardinality().to_vec();

        let output_frame = OutputFrame::new();
        let field_scope = scope.push(&self.plan, vec![Frame::Output(output_frame.clone())]);
        let mut out_fields: Vec<FieldDef> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut spans: HashMap<String, Span> = HashMap::new();
        // Each `*` of a record, with the fields that came through it.
        let mut stars: Vec<(Arc<Links>, HashSet<String>)> = Vec::new();

        for field in fields {
            match field {
                Field::Star(star) => {
                    // `*` is `f: it.f` for each field `f` of the bound value.
                    let Some(bound_frame) = innermost_bound_frame(scope) else {
                        return Err(annotation_error("'*' has nothing to expand", star.span));
                    };
                    let bound_input = bound_frame.input;
                    if is_dynamic(self.ty(bound_input)) {
                        return Err(annotation_error(
                            "'*' cannot expand a dynamic value: its fields are unknown; name them",
                            star.span,
                        ));
                    }
                    let Kind::Struct(star_struct) = element_kind(self.ty(bound_input)).clone()
                    else {
                        return Err(annotation_error("'*' needs a struct to expand", star.span));
                    };
                    let mut through = HashSet::new();
                    for field_def in &star_struct.fields {
                        if seen.contains(&field_def.name) {
                            continue;
                        }
                        through.insert(field_def.name.clone());
                        let access = self.field_access(bound_input, &field_def.name);
                        self.set_default_span(access, star.span);
                        self.add_field(
                            &input_cardinality,
                            &output_frame,
                            &mut out_fields,
                            &mut seen,
                            &mut spans,
                            &field_def.name,
                            access,
                            star.span,
                        );
                    }
                    if let Some(links) = &star_struct.links {
                        stars.push((links.clone(), through));
                    }
                }
                Field::Named(named) => {
                    if seen.contains(&named.name) {
                        return Err(annotation_error(
                            format!("duplicate field {}", py_repr_str(&named.name)),
                            named.span,
                        )
                        .with_also(spans.get(&named.name).copied()));
                    }
                    let node = self.visit(&named.expr, &field_scope)?;
                    self.add_field(
                        &input_cardinality,
                        &output_frame,
                        &mut out_fields,
                        &mut seen,
                        &mut spans,
                        &named.name,
                        node,
                        named.span,
                    );
                }
            }
        }

        // A struct that expands a record reads its links still, those whose
        // key came through the `*`; a field of a link's name comes first.
        let mut struct_type = NqlType::structure(out_fields, false);
        if let Kind::Struct(made) = &mut struct_type.kind {
            made.links = kept_links(&stars);
        }
        let entries = output_frame.entries();

        // A struct without fields has nothing to give its rows.
        if entries.is_empty() {
            let empty = self.add_node(NodeKind::Struct { fields: entries }, struct_type);
            self.set_default_span(empty, span);
            let lifted = self.lift_to_context(empty, 0, scope.context(), span);
            return Ok((lifted, spans));
        }

        let output_type = wrap(struct_type, &input_cardinality);
        let node = self.add_node(NodeKind::Struct { fields: entries }, output_type);
        self.set_default_span(node, span);
        Ok((node, spans))
    }

    /// Adds the field `name` built as `node` to the struct being built.
    #[allow(clippy::too_many_arguments)]
    fn add_field(
        &self,
        input_cardinality: &[Axis],
        output_frame: &OutputFrame,
        out_fields: &mut Vec<FieldDef>,
        seen: &mut HashSet<String>,
        spans: &mut HashMap<String, Span>,
        name: &str,
        node: NodeId,
        span: Span,
    ) {
        let field_type = relative_field_type(self.ty(node), input_cardinality);
        out_fields.push(FieldDef::new(name, field_type));
        seen.insert(name.to_string());
        spans.insert(name.to_string(), span);
        output_frame.push(name, node);
    }
}

/// The call as `Function::build` sees it (Python's inner `_BuilderCall`): it
/// gives each of `parameters` its argument, built in `scope` when the function
/// asks for it; `span` is the call's.
struct BuilderCall<'c, 'a> {
    builder: &'c mut Builder<'a>,
    parameters: Vec<Parameter>,
    given: HashMap<String, &'c Expression>,
    scope: &'c Scope,
    span: Span,
    /// What `trial` kept for `undo`.
    trial: Option<Checkpoint>,
    /// Per argument applied so far, the span of the field that produced each
    /// output field.
    function_spans: HashMap<String, HashMap<String, Span>>,
}

impl BuilderCall<'_, '_> {
    /// The parameter the call binds that is called `name`.
    fn parameter(&self, name: &str) -> &Parameter {
        self.parameters
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("the call binds no parameter {name:?}"))
    }
}

impl Call for BuilderCall<'_, '_> {
    fn span(&self) -> Span {
        self.span
    }

    fn context(&self) -> Cardinality {
        self.scope.context().cardinality().to_vec()
    }

    fn type_catalog(&self) -> &dyn TypeCatalog {
        self.builder.type_catalog
    }

    fn parameter_names(&self) -> Vec<&'static str> {
        self.parameters.iter().map(|p| p.name).collect()
    }

    fn uses_default_argument(&self, name: &str) -> bool {
        self.parameter(name);
        !self.given.contains_key(name)
    }

    fn sibling_named(&self, name: &str) -> Option<String> {
        let Expression::NameRef(written) = self.given.get(name)? else {
            return None;
        };
        is_sibling(&self.builder.plan, self.scope, &written.name).then(|| written.name.clone())
    }

    fn argument(&mut self, name: &str) -> Result<Argument, NqlError> {
        let expression = self.given[name];
        let span = expression.span();
        let node = self.builder.visit(expression, self.scope)?;
        Ok(Argument { node, span })
    }

    fn lift(&mut self, producer: NodeId, donor: NodeId, span: Span) -> NodeId {
        self.builder.lift_operand(producer, donor, span)
    }

    fn literal(
        &mut self,
        value: Value,
        ty: PrimitiveType,
        rows: Option<(NodeId, usize)>,
        span: Span,
    ) -> NodeId {
        self.builder.constant(value, ty, rows, span)
    }

    fn coerce(&mut self, node: NodeId, target: &NqlType, span: Span) -> NodeId {
        let depth = self.scope.context().cardinality().len();
        self.builder.coerce(node, target, depth, span)
    }

    fn trial(&mut self) {
        self.trial = Some(self.builder.checkpoint());
    }

    fn undo(&mut self) {
        let checkpoint = self.trial.take().expect("a trial");
        self.builder.restore(checkpoint);
    }

    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId {
        self.builder.cast(operand, conversion, span)
    }

    fn apply_argument(
        &mut self,
        name: &str,
        to: NodeId,
        it: Option<NodeId>,
    ) -> Result<NodeId, NqlError> {
        // The struct the call gives, or else the default `{*}`.
        let parameter = self.parameter(name).clone();
        let uses_default = self.uses_default_argument(name);
        let struct_ = if uses_default {
            assert!(
                parameter.default == Some(ParameterDefault::AllFields),
                "parameter {name:?} left out has no default `{{*}}`"
            );
            let star = Field::Star(ast::Star::new(AstId::SYNTHETIC, self.span));
            Cow::Owned(ast::Struct::new(
                AstId::SYNTHETIC,
                self.span,
                vec![star],
                None,
            ))
        } else {
            let given = self.given[name];
            let Expression::Struct(struct_) = given else {
                let example = parameter
                    .example
                    .expect("an argument that is a struct has one");
                return Err(annotation_error(
                    format!("'{name}:' must be a struct, e.g. {name}: {example}"),
                    given.span(),
                ));
            };
            Cow::Borrowed(struct_)
        };
        // Applied to each element of `to`, in the context of `to`: an input
        // frame for the element, then, given `it`, one over `it`, paired with
        // the same rows. `*` expands the last, and the binder names it.
        let mut frames = vec![Frame::Input(InputFrame { input: to })];
        if let Some(it) = it {
            frames.push(Frame::Input(InputFrame { input: it }));
        }
        // The struct's input: the element, or the `it` given.
        let struct_input = it.unwrap_or(to);
        frames.push(Frame::BoundName(BoundNameFrame {
            input: struct_input,
            bound_name: bound_name(struct_.binder.as_ref()),
        }));
        // Once per immediate element of `to`, one axis past `K`.
        let depth = self.scope.context().cardinality().len() + 1;
        let context = Context::new(&self.builder.plan, to, depth);
        let argument_scope = self.scope.enter(&self.builder.plan, context, frames);
        let (node, spans) =
            self.builder
                .visit_struct(&struct_.fields, &argument_scope, struct_.span)?;
        assert!(
            same_cardinality(
                &cardinality_of(self.builder.ty(node)),
                prefix(&cardinality_of(self.builder.ty(to)), depth)
            ),
            "a function argument's struct is not one per element of what it is applied to"
        );
        if let Some(it) = it {
            // `it` spans its first read and, when the struct does not read
            // it, the struct.
            self.builder.set_default_span(it, struct_.span);
        }
        if !uses_default {
            // A given argument has a type to show. A default is synthesized
            // for this call only, so it is not recorded.
            self.builder.built.insert(struct_.id, node);
            self.builder
                .record_binder(struct_.binder.as_ref(), struct_input);
        }
        self.function_spans.insert(name.to_string(), spans);
        Ok(node)
    }

    fn argument_is_struct(&self, name: &str) -> bool {
        matches!(self.given[name], Expression::Struct(_))
    }

    fn apply_expression(&mut self, name: &str, to: NodeId) -> Result<NodeId, NqlError> {
        let given: &Expression = self.given[name];
        let (binder, body) = match given {
            Expression::Lambda(lambda) => (Some(&lambda.binder), &*lambda.body),
            body => (None, body),
        };
        let depth = self.scope.context().cardinality().len() + 1;
        let context = Context::new(&self.builder.plan, to, depth);
        self.builder.record_binder(binder, to);
        let scope = self.builder.element_scope(to, self.scope, context, binder);
        let node = self.builder.visit(body, &scope)?;
        if let Expression::Lambda(lambda) = given {
            self.builder.built.insert(lambda.id, node);
        }
        Ok(node)
    }

    fn set_span(&mut self, node: NodeId, span: Span) {
        self.builder.set_span(node, span);
    }

    fn function_span(&self, name: &str, field: &str) -> Span {
        self.function_spans[name][field]
    }

    fn plan(&self) -> &Plan {
        &self.builder.plan
    }

    fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId {
        self.builder.add_node(kind, output_type)
    }
}
