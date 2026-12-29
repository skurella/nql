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
//! Each visit, and each list function's `build`, checks what the query could
//! get wrong about a node before it builds that node, so a node's own
//! invariants (`Plan::add`) never report a user's error. (`group` builds its
//! key before checking the key's names: the key's errors come first, and its
//! node does not depend on them.)
//!
//! No optimization passes run here; this is the literal AST-built form.
//!
//! The type catalog gives literals their types and values, and its conversions
//! declared implicit are the casts the builder inserts: where the signature
//! chosen for an operator or aggregate takes another element type than an
//! argument has, and on the side of `??` whose element converts to the other's
//! (`cast`).
//!
//! A `Builder` builds one query once. The scope is a persistent value
//! (`plan::scope::Scope`, `Rc` links), not a stack: an output frame is changed
//! in place while sibling scopes are made around it, and `apply_argument`
//! enters a scope inside a call.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::plan::arguments::call_parameters;
use crate::plan::catalog::{Conversion, SchemaCatalog, TypeCatalog};
use crate::plan::functions::{
    Argument, Call, DefaultArgument, Function, FunctionCatalog, Parameter, ParameterList, PassedBy,
};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::scope::{
    BoundNameFrame, Context, Frame, InputFrame, OutputFrame, Resolution, Scope, bound_name,
    innermost_bound_frame, innermost_bound_name, resolve,
};
use crate::syntax::ast::{
    self, AstId, Binder, Expression, Field, IT, KEYWORD_OPERATORS, NamedArgument,
};
use crate::syntax::literal_text::LiteralForm;
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;
use crate::types::alignment::{Alignment, Minted, Origin};
use crate::types::cardinality::{Axis, Cardinality};
use crate::types::nql_type::{
    ElementKind, FieldDef, Kind, NqlType, PrimitiveType, StructType, common_type,
    effective_field_type, relative_field_type,
};
use crate::types::value::{Scalar, TypeValue, TypeValueKind};

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

fn unsupported_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Unsupported, message, span)
}

/// What a built query leaves for tooling and the executor: the plan, its root,
/// the node built for each AST node, and the source span of each node.
#[derive(Debug)]
pub struct Built {
    pub plan: Plan,
    pub root: NodeId,
    built: HashMap<AstId, NodeId>,
    spans: Vec<Option<Span>>,
}

impl Built {
    /// The node built for an AST node (or a binder, or a given function
    /// argument's struct), lifted to its context.
    pub fn lqp_of(&self, id: AstId) -> NodeId {
        *self
            .built
            .get(&id)
            .unwrap_or_else(|| panic!("no node built for {id:?}"))
    }

    /// [`Built::lqp_of`], or None for an AST node no node was built for.
    pub fn try_lqp_of(&self, id: AstId) -> Option<NodeId> {
        self.built.get(&id).copied()
    }

    /// The type of a built AST node: its node's output type.
    pub fn type_of(&self, id: AstId) -> &NqlType {
        self.plan.output_type(self.lqp_of(id))
    }

    /// The query text a node came from, if this builder built it.
    pub fn source_span(&self, node: NodeId) -> Option<Span> {
        self.spans.get(node.index()).copied().flatten()
    }
}

/// Builds one query's plan.
pub struct Builder<'a> {
    catalog: &'a SchemaCatalog,
    functions: &'a FunctionCatalog,
    type_catalog: &'a dyn TypeCatalog,
    plan: Plan,
    /// The node for every AST node visited so far, and for a binder and a
    /// given function argument's struct.
    built: HashMap<AstId, NodeId>,
    /// Source span for each node: the first AST node that produced it, or for
    /// nodes the builder adds itself (lifts, group keys, `*` reads) the source
    /// they stand for.
    spans: Vec<Option<Span>>,
    /// The read of each field of each producer built so far: one node per
    /// producer and field (`field_access`). An early optimization, for more
    /// concise unoptimized plans; correctness does not need it.
    field_accesses: HashMap<(NodeId, String), NodeId>,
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
        }
    }

    /// Builds the plan of `node`.
    pub fn build(mut self, node: &Expression) -> Result<Built, NqlError> {
        let scope = Scope::root(self.catalog, self.type_catalog);
        let root = self.visit(node, &scope)?;
        Ok(Built {
            plan: self.plan,
            root,
            built: self.built,
            spans: self.spans,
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
        self.spans[node.index()].get_or_insert(span);
    }

    fn output_type(&self, node: NodeId) -> &NqlType {
        self.plan.output_type(node)
    }

    fn depth_of(&self, node: NodeId) -> usize {
        self.output_type(node).depth()
    }

    // --- Visiting ----------------------------------------------------------

    /// The node of `node`, evaluated once per row of the context `K` of
    /// `scope`.
    fn visit(&mut self, node: &Expression, scope: &Scope<'a>) -> Result<NodeId, NqlError> {
        assert!(!self.built.contains_key(&node.id()), "AST node built twice");
        let result = self.visit_expression(node, scope)?;
        Ok(self.record(node, result))
    }

    /// The node of `node`, by its form. Apart from `visit`, so that each form's
    /// `?` does not add to the stack frame of the recursion.
    fn visit_expression(
        &mut self,
        node: &Expression,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        match node {
            Expression::Literal(literal) => Ok(self.visit_literal(literal, scope)),
            Expression::Struct(struct_) => self.visit_struct_literal(struct_, scope),
            Expression::ListLiteral(list) => self.visit_list_literal(list, scope),
            Expression::Dot(dot) => self.visit_dot(dot, scope),
            Expression::Bracket(bracket) => self.visit_bracket(bracket, scope),
            Expression::FieldAccess(access) => {
                self.visit_field_access(access, Self::dot_source(scope))
            }
            Expression::StructProjection(projection) => {
                self.struct_projection(projection, Self::dot_source(scope), scope)
            }
            Expression::ValueProjection(projection) => {
                self.value_projection(projection, Self::dot_source(scope), scope)
            }
            Expression::BinaryExpr(binary) => self.visit_binary_expr(binary, scope),
            Expression::UnaryExpr(unary) => self.visit_unary_expr(unary, scope),
            Expression::Call(call) => self.visit_call(call, scope),
            Expression::NameRef(name_ref) => self.visit_name_ref(name_ref, scope),
            Expression::Pipe(pipe) => self.visit_pipe(pipe, scope),
            Expression::Coalesce(coalesce) => self.visit_coalesce(coalesce, scope),
            Expression::AssertPresent(assert_present) => {
                self.visit_assert_present(assert_present, scope)
            }
            Expression::Cast(cast) => {
                Err(annotation_error("casts are not implemented yet", cast.span))
            }
        }
    }

    /// Record `result` as the node of `node`. First span wins: a node shared
    /// by a wrapper (a pipe returns its body's node) keeps the inner span, and
    /// a sibling ref keeps its definition's.
    fn record(&mut self, node: &Expression, result: NodeId) -> NodeId {
        self.set_default_span(result, Self::own_span(node));
        self.built.insert(node.id(), result);
        result
    }

    /// The query text of `node` itself: a bracket or projection step is its
    /// own `[...]`, `.{...}` or `.(...)`, not its input.
    fn own_span(node: &Expression) -> Span {
        match node {
            Expression::Bracket(bracket) => bracket.suffix_span,
            Expression::StructProjection(projection) => projection.suffix_span,
            Expression::ValueProjection(projection) => projection.suffix_span,
            other => other.span(),
        }
    }

    /// A literal is one value, lifted to the context `K` with zip depth 0: the
    /// same value in every row.
    fn visit_literal(&mut self, node: &ast::Literal, scope: &Scope<'a>) -> NodeId {
        let (output_type, value) = match node.form {
            LiteralForm::Bool => (scalar_type(PrimitiveType::Bool), node.value.clone()),
            LiteralForm::Int | LiteralForm::Float | LiteralForm::Text => {
                self.type_catalog.literal(node.form, &node.value)
            }
        };
        let literal = self.add_node(NodeKind::Literal { value }, output_type);
        self.set_default_span(literal, node.span);
        self.lift_to_context(literal, 0, scope.context(), node.span)
    }

    /// `source.body` (docs/language/steps.md): `body` is built once per
    /// immediate element of `source`, one axis past the context `K` when
    /// `source` is a list there, or once per row of `K` when it is one value.
    /// Its first step applies to that element, which the dot binds to `it`:
    /// `.f` is `it.f`. The dot gives no other names, so a step sees only the
    /// names of the element it is applied to.
    fn visit_dot(&mut self, node: &ast::Dot, scope: &Scope<'a>) -> Result<NodeId, NqlError> {
        let source = self.visit(&node.source, scope)?;
        let context_depth = scope.context().depth;
        let is_list = self.depth_of(source) > context_depth;
        // The body's rows: the source's elements, its first axis past `K`
        // when it is a list there; when they are lists too, so are their
        // fields.
        let body_context = Context {
            input: Some(source),
            depth: context_depth + usize::from(is_list),
        };
        let dot_frame = Frame::BoundName(BoundNameFrame {
            input: source,
            bound_name: IT.to_string(),
        });
        let body_scope = scope.enter(&self.plan, body_context, vec![dot_frame]);
        self.visit(&node.body, &body_scope)
    }

    /// `operand[p]` filters `operand`, which must be a list in each row of the
    /// context `K`: `p` is evaluated once per element, one axis past `K`. In a
    /// dot's body the operand is what the step on its left gives, so `xs.f[p]`
    /// is `xs.(f[p])`.
    fn visit_bracket(
        &mut self,
        node: &ast::Bracket,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let context_depth = scope.context().depth;

        // The operand must be a list in each row of `K`.
        if self.depth_of(operand) <= context_depth {
            return Err(annotation_error(
                "filter requires a list, but what it follows is a single value",
                node.operand.span(),
            ));
        }

        // Build the predicate once per element.
        let predicate_context = Context {
            input: Some(operand),
            depth: context_depth + 1,
        };
        self.filter(node, operand, scope, predicate_context)
    }

    /// The source of the dot whose body is being built in `scope`, which the
    /// step written with that dot is applied to: in `x.a[p].b`, the value of
    /// `x` for `.a`. `visit_dot` binds it to `it` in the frame it pushes last,
    /// and nothing is pushed between a dot and its step.
    fn dot_source(scope: &Scope<'a>) -> NodeId {
        match scope.last_frame() {
            Frame::BoundName(bound) if bound.bound_name == IT => bound.input,
            _ => panic!("a step outside a dot's body"),
        }
    }

    /// The step `.name` applied to `object`.
    fn visit_field_access(
        &mut self,
        node: &ast::FieldAccess,
        object: NodeId,
    ) -> Result<NodeId, NqlError> {
        let ElementKind::Struct(object_struct) = self.output_type(object).element_kind() else {
            return Err(annotation_error(
                "cannot access field on non-struct type",
                node.span,
            ));
        };
        if object_struct.field(&node.name).is_none() {
            let message = format!("no field {}", py_repr_str(&node.name));
            return Err(annotation_error(message, node.span));
        }
        Ok(self.field_access(object, &node.name))
    }

    /// The read of field `field_name` of `producer`'s element: one node per
    /// producer and field, however the query reads it (a name, `it.f`, `.f`,
    /// `*`).
    fn field_access(&mut self, producer: NodeId, field_name: &str) -> NodeId {
        let key = (producer, field_name.to_string());
        if let Some(&access) = self.field_accesses.get(&key) {
            return access;
        }
        let producer_type = self.output_type(producer);
        let field = producer_type
            .struct_element()
            .field(field_name)
            .unwrap_or_else(|| panic!("no field {field_name}"));
        let output_type = effective_field_type(&field.field_type, producer_type);
        let kind = NodeKind::FieldAccess {
            producer,
            field_name: field_name.to_string(),
        };
        let access = self.add_node(kind, output_type);
        self.field_accesses.insert(key, access);
        access
    }

    /// `left op right`: a call of the scalar function the catalog has for the
    /// symbol, with two arguments.
    fn visit_binary_expr(
        &mut self,
        node: &ast::BinaryExpr,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let function = self.operator(&node.op, 2, node.span)?;
        self.call(
            function.as_ref(),
            &[&node.left, &node.right],
            &[],
            scope,
            node.span,
        )
    }

    /// `op operand`: a call of the scalar function the catalog has for the
    /// symbol, with one argument.
    fn visit_unary_expr(
        &mut self,
        node: &ast::UnaryExpr,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let function = self.operator(&node.op, 1, node.span)?;
        self.call(function.as_ref(), &[&node.operand], &[], scope, node.span)
    }

    /// The scalar function the catalog has for an operator's symbol or
    /// keyword, with a signature for `arity` operands (`-` has both).
    fn operator(
        &self,
        symbol: &str,
        arity: usize,
        span: Span,
    ) -> Result<Arc<dyn Function>, NqlError> {
        let kind = if arity == 1 {
            "unary operator"
        } else {
            "operator"
        };
        let unknown = || {
            let message = format!("unknown {kind} {}", py_repr_str(symbol));
            annotation_error(message, span)
        };
        let function = self.functions.function(symbol).ok_or_else(unknown)?;
        let op = function.as_scalar().ok_or_else(unknown)?;
        let mut signatures = op.signatures.iter();
        if !signatures.any(|signature| signature.parameters.len() == arity) {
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
    fn visit_coalesce(
        &mut self,
        node: &ast::Coalesce,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let value = self.visit(&node.value, scope)?;
        let fallback = self.visit(&node.fallback, scope)?;
        let (value, fallback) = self.coalesce_operands(node, scope, value, fallback)?;

        // The fallback, one value per row of `K`, lifted to each value
        // resolved.
        let fallback = self.lift_operand(fallback, value, node.fallback.span());
        let element = NqlType {
            kind: self.output_type(fallback).element_kind().to_kind(),
            optional: self.output_type(fallback).element().optional,
        };
        let output_type = element.wrap(&self.output_type(value).cardinality());
        Ok(self.add_node(NodeKind::Coalesce { value, fallback }, output_type))
    }

    /// The checks of `??`, and its operands, the one whose element converts
    /// to the other's cast.
    fn coalesce_operands(
        &mut self,
        node: &ast::Coalesce,
        scope: &Scope<'a>,
        mut value: NodeId,
        mut fallback: NodeId,
    ) -> Result<(NodeId, NodeId), NqlError> {
        let value_type = self.output_type(value).clone();
        let fallback_type = self.output_type(fallback).clone();
        let depth = scope.context().depth;

        // The level resolved: the outermost optional one from `K` inward.
        let Some(resolved_depth) = value_type.outermost_optional_depth(depth) else {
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
        let value_is_one_per_row = value_type.depth() == depth;
        let resolved_is_list = value_type.depth() > resolved_depth;
        let fallback_is_list = fallback_type.depth() > depth;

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

        // The element: the same on both sides, or the side whose element
        // converts to the other's by an implicit conversion is cast.
        let value_element = value_type.element_kind();
        let fallback_element = fallback_type.element_kind();
        if value_element != fallback_element {
            let to_fallback = self
                .type_catalog
                .implicit_conversion(value_element, fallback_element);
            let to_value = self
                .type_catalog
                .implicit_conversion(fallback_element, value_element);
            match (to_fallback, to_value) {
                (Some(_), Some(_)) => {
                    return Err(annotation_error(
                        "'??' is ambiguous for these types: each side converts to the other",
                        node.span,
                    ));
                }
                (Some(conversion), None) => {
                    value = self.cast(value, &conversion, node.value.span());
                }
                (None, Some(conversion)) => {
                    fallback = self.cast(fallback, &conversion, node.fallback.span());
                }
                (None, None) => return Err(mismatch()),
            }
        }
        Ok((value, fallback))
    }

    /// `x!`: `x` with its outermost `?` going inward from the context `K` made
    /// present: the value per row of `K` or, on a list that is not optional,
    /// the first optional level inside it.
    fn visit_assert_present(
        &mut self,
        node: &ast::AssertPresent,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let context_depth = scope.context().depth;
        let operand_type = self.output_type(operand);
        let Some(depth) = operand_type.outermost_optional_depth(context_depth) else {
            return Err(annotation_error(
                "'!' needs an optional value",
                node.operand.span(),
            ));
        };
        let output_type = operand_type.present_at(depth);
        Ok(self.add_node(NodeKind::AssertPresent { operand, depth }, output_type))
    }

    /// A struct literal is one struct per row of its context K (`()` outside
    /// any). It binds nothing: `it` and every other name in it resolve as
    /// around it, and `*` expands the fields of the value bound around it.
    fn visit_struct_literal(
        &mut self,
        node: &ast::Struct,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        if let Some(binder) = &node.binder {
            return Err(annotation_error(
                "a struct literal takes no binder",
                binder.span,
            ));
        }
        let (struct_, _) = self.visit_struct(&node.fields, scope, node.span)?;
        Ok(struct_)
    }

    /// `[e1, e2, ...]` is one list per row of its context `K`: each element is
    /// evaluated in `K`, and the list mints a fresh alignment. The elements
    /// have the same type apart from `?`, and the list's element is optional
    /// wherever one of them is (docs/language/lists.md).
    fn visit_list_literal(
        &mut self,
        node: &ast::ListLiteral,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        if node.elements.is_empty() {
            return Err(annotation_error("'[]' has no element type", node.span));
        }
        let mut elements = Vec::with_capacity(node.elements.len());
        for element in &node.elements {
            elements.push(self.visit(element, scope)?);
        }
        self.list_literal(node, scope, elements)
    }

    /// The node of the list literal `node`, whose elements are built.
    fn list_literal(
        &mut self,
        node: &ast::ListLiteral,
        scope: &Scope<'a>,
        elements: Vec<NodeId>,
    ) -> Result<NodeId, NqlError> {
        // The elements' types past `K` have a common type.
        let mut cardinality = scope.context().cardinality(&self.plan);
        let element_types: Vec<NqlType> = elements
            .iter()
            .map(|&element| relative_field_type(self.output_type(element), &cardinality))
            .collect();
        let element_types: Vec<&NqlType> = element_types.iter().collect();
        let Some(common) = common_type(&element_types, Minted::Literal) else {
            return Err(annotation_error(
                "the list literal's elements have different types",
                node.span,
            ));
        };

        // One list per row of `K`, holding their common type.
        let depth = cardinality.len();
        cardinality.push(fresh_axis(Minted::Literal, false));
        let output_type = common.wrap(&cardinality);
        Ok(self.add_node(NodeKind::ListLiteral { elements, depth }, output_type))
    }

    /// A name is paired with the rows of the context of the frame it resolves
    /// in, and broadcast over the rest of the current context `K`
    /// (docs/implementation/lifts.md). Its value, stored at cardinality `c` in
    /// a frame whose context has length `d`, is at `K` followed by `c[d:]`
    /// here; when `d` is shorter than `K` it is lifted with zip depth `d`.
    fn visit_name_ref(
        &mut self,
        node: &ast::NameRef,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let Some((resolution, resolution_context)) = resolve(&self.plan, scope, &node.name) else {
            return Err(unresolved_name(node, scope));
        };
        // The value where it is stored, lifted to the current context.
        let stored = match resolution {
            Resolution::Node(stored) => stored,
            Resolution::InputField {
                producer,
                field_name,
            } => self.field_access(producer, &field_name),
            Resolution::Table(key) => self.scan(key),
            Resolution::TypeName(primitive) => self.type_literal(primitive),
        };
        let zip_depth = resolution_context.depth;
        assert!(zip_depth <= scope.context().depth);
        assert!(zip_depth <= self.depth_of(stored));
        self.set_default_span(stored, node.span);
        Ok(self.lift_to_context(stored, zip_depth, scope.context(), node.span))
    }

    /// A scan of the table `key`, a fresh one per lookup.
    fn scan(&mut self, key: String) -> NodeId {
        let output_type = self
            .catalog
            .get_type(&key)
            .unwrap_or_else(|| panic!("no table {key}"))
            .clone();
        self.add_node(NodeKind::Scan { key }, output_type)
    }

    /// A literal whose value is the type `primitive`, a fresh one per lookup.
    fn type_literal(&mut self, primitive: PrimitiveType) -> NodeId {
        let value = Scalar::Type(TypeValue {
            kind: TypeValueKind::Primitive(primitive),
            optional: false,
        });
        let output_type = scalar_type(PrimitiveType::Type);
        self.add_node(NodeKind::Literal { value }, output_type)
    }

    /// `stored`, the value of a name, literal or struct without fields, read
    /// in `context`: zipped with the first `zip_depth` axes of the context and
    /// broadcast over the rest; the lift's source is `span`. When `zip_depth`
    /// is the whole context, the value is already at the context and is
    /// returned unchanged.
    fn lift_to_context(
        &mut self,
        stored: NodeId,
        zip_depth: usize,
        context: Context,
        span: Span,
    ) -> NodeId {
        if zip_depth == context.depth {
            return stored;
        }
        let donor = context
            .input
            .expect("a context of rows has an input to lift to");
        self.lift(stored, donor, zip_depth, context.depth, span)
    }

    /// `operand` converted by `conversion`, an implicit cast whose source is
    /// `span`, the operand as the query writes it at this use. The cast keeps
    /// the operand's axes, and its element is optional where the operand's is.
    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId {
        let operand_type = self.output_type(operand);
        let element = NqlType {
            kind: Kind::Primitive(conversion.target.clone()),
            optional: operand_type.element().optional,
        };
        let output_type = element.wrap(&operand_type.cardinality());
        let kind = NodeKind::Cast {
            operand,
            conversion: conversion.clone(),
            cast_if: false,
        };
        let cast = self.add_node(kind, output_type);
        self.set_span(cast, span);
        cast
    }

    /// `producer` lifted to `donor` when it is shorter: it is one value per
    /// row of the context, so it is zipped with all its axes.
    fn lift_operand(&mut self, producer: NodeId, donor: NodeId, span: Span) -> NodeId {
        let producer_depth = self.depth_of(producer);
        let donor_depth = self.depth_of(donor);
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
        let producer_type = self.output_type(producer);
        let mut cardinality = self.output_type(donor).cardinality();
        cardinality.truncate(depth);
        cardinality.extend_from_slice(&producer_type.cardinality()[zip_depth..]);
        // A lift repeats values: the element is optional where the producer's
        // is.
        let output_type = producer_type.element().clone().wrap(&cardinality);
        let kind = NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        };
        let lift = self.add_node(kind, output_type);
        self.set_span(lift, span);
        lift
    }

    /// A call resolves its name before its arguments, so the first unknown
    /// function in source order is reported. An operator spelled as a keyword
    /// is reached only as an operator: `and(a, b)` calls no function.
    fn visit_call(&mut self, node: &ast::Call, scope: &Scope<'a>) -> Result<NodeId, NqlError> {
        let function = if KEYWORD_OPERATORS.contains(&node.name.as_str()) {
            None
        } else {
            self.functions.function(&node.name)
        };
        let Some(function) = function else {
            let message = format!("unknown function {}", py_repr_str(&node.name));
            return Err(annotation_error(message, node.span));
        };
        let positional: Vec<&Expression> = node.args.iter().collect();
        self.call(
            function.as_ref(),
            &positional,
            &node.named_args,
            scope,
            node.span,
        )
    }

    /// A call of any function, an operator included. The arguments are checked
    /// against the function's parameters (`call_parameters`) before any is
    /// visited. The function then types the call and builds its node
    /// (`Function::build`), asking for each argument when it needs it, built
    /// in the call's scope or applied to each element of a list, as it asks.
    fn call(
        &mut self,
        function: &dyn Function,
        positional: &[&Expression],
        named: &[NamedArgument],
        scope: &Scope<'a>,
        span: Span,
    ) -> Result<NodeId, NqlError> {
        let parameters = call_parameters(function, positional.len(), named, span)?;
        let mut call = BuilderCall::new(self, parameters, positional, named, scope, span);
        let result = function.build(&mut call)?;

        // Every argument the call gives is built, so its errors are reported
        // and it has a type to show.
        let named = named.iter().map(|argument| &*argument.expr);
        let mut expressions = positional.iter().copied().chain(named);
        assert!(
            expressions.all(|expression| self.built.contains_key(&expression.id())),
            "a function left an argument unbuilt"
        );
        Ok(result)
    }

    /// The bracket `[p]` over `input`: it filters the immediate elements of
    /// `input`, the last axis of `context`, with `p` evaluated once per row of
    /// `context`.
    fn filter(
        &mut self,
        node: &ast::Bracket,
        input: NodeId,
        scope: &Scope<'a>,
        context: Context,
    ) -> Result<NodeId, NqlError> {
        let depth = context.depth;

        self.record_binder(node.binder.as_ref(), input);
        let predicate_scope = self.element_scope(input, scope, context, node.binder.as_ref());
        let predicate = self.visit(&node.expr, &predicate_scope)?;
        let predicate_type = self.output_type(predicate);
        // The predicate starts with the context's axes; it must be one bool
        // per row of them, not a list per row.
        if predicate_type.depth() != depth {
            return Err(annotation_error(
                "filter predicate has incompatible cardinality: it's a list for each element",
                node.expr.span(),
            ));
        }
        if predicate_type.element_kind() != ElementKind::Primitive(&PrimitiveType::Bool) {
            return Err(annotation_error(
                "filter predicate must be bool",
                node.expr.span(),
            ));
        }
        if predicate_type.element().optional {
            return Err(annotation_error(
                "filter predicate must be bool, not bool?",
                node.expr.span(),
            ));
        }
        // The filter keeps the elements as they are, and the filtered list may
        // be null where the input's is.
        let input_type = self.output_type(input);
        let mut cardinality = input_type.cardinality();
        cardinality[depth - 1] = fresh_axis(Minted::Rows, cardinality[depth - 1].optional);
        let output_type = input_type.element().clone().wrap(&cardinality);
        Ok(self.add_node(NodeKind::Filter { input, predicate }, output_type))
    }

    /// `x | e` (docs/language/pipe.md). Both sides are visited in the pipe's
    /// own context, so `x | it` types as `x`. A pipe has no node of its own:
    /// the bound name (`it` or the binder's) in the body is a direct edge to
    /// the input's node.
    fn visit_pipe(&mut self, node: &ast::Pipe, scope: &Scope<'a>) -> Result<NodeId, NqlError> {
        let input = self.visit(&node.input, scope)?;
        self.record_binder(node.binder.as_ref(), input);
        let frame = Frame::BoundName(BoundNameFrame {
            input,
            bound_name: bound_name(node.binder.as_ref()),
        });
        let body_scope = scope.push(&self.plan, vec![frame]);
        self.visit(&node.body, &body_scope)
    }

    /// The step `.{b => fields}`, which is `.(b => {fields})`: the struct is
    /// built once per element of `input`, the source of the dot whose body it
    /// starts.
    fn struct_projection(
        &mut self,
        node: &ast::StructProjection,
        input: NodeId,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let struct_ = &node.struct_;
        let step = self.enter_step(input, scope, struct_.binder.as_ref(), node.suffix_span);
        let (value, _) = self.visit_struct(&struct_.fields, &step.element_scope, struct_.span)?;
        Ok(self.projection(step, value))
    }

    /// The step `.(b => expr)`, typed like one struct projection field
    /// (docs/language/projection.md): `expr` is built once per element of
    /// `input`, the source of the dot whose body it is.
    fn value_projection(
        &mut self,
        node: &ast::ValueProjection,
        input: NodeId,
        scope: &Scope<'a>,
    ) -> Result<NodeId, NqlError> {
        let step = self.enter_step(input, scope, node.binder.as_ref(), node.suffix_span);
        let value = self.visit(&node.expr, &step.element_scope)?;
        Ok(self.projection(step, value))
    }

    /// The scope of a projection step applied to `input` in `scope`, the body
    /// of the dot whose source is `input`: its value is built in it once per
    /// row of the context of `scope`, with the element's fields in scope and
    /// the element bound to `binder`, or `it` without one.
    fn enter_step(
        &mut self,
        input: NodeId,
        scope: &Scope<'a>,
        binder: Option<&Binder>,
        span: Span,
    ) -> Step<'a> {
        let context = scope.context();
        let context_input = context
            .input
            .expect("a projection step outside a dot's body");
        // Where the element may be null, one optional value per row or a
        // list's optional element, the step skips null: the value is built
        // over `input!`, spanned at the step's own text `span`, and the step
        // gives null where `input` is.
        let skips_null = self.output_type(input).is_optional_at(context.depth);
        let mut element = input;
        if skips_null {
            let output_type = self.output_type(input).present_at(context.depth);
            let kind = NodeKind::AssertPresent {
                operand: input,
                depth: context.depth,
            };
            element = self.add_node(kind, output_type);
            self.set_span(element, span);
        }
        self.record_binder(binder, element);
        Step {
            input: context_input,
            depth: context.depth,
            skips_null,
            element_scope: self.element_scope(element, scope, context, binder),
        }
    }

    /// The projection node of `step`, whose value is `value`. The projection's
    /// input is the context's input: the step's input, or the donor when its
    /// elements are lists.
    fn projection(&mut self, step: Step<'a>, value: NodeId) -> NodeId {
        let mut output_type = self.output_type(value).clone();
        if step.skips_null {
            output_type = output_type.optional_at(step.depth);
        }
        let kind = NodeKind::Projection {
            input: step.input,
            value,
            depth: step.depth,
        };
        self.add_node(kind, output_type)
    }

    /// The scope of a body evaluated once per element of `input`, per row of
    /// `context`: a projection step's value or a filter predicate. It is
    /// `scope` plus an input frame, which resolves the element's fields, and a
    /// bound-name frame that binds the element to the binder's name, `it`
    /// without one (docs/language/it-and-binders.md).
    fn element_scope(
        &self,
        input: NodeId,
        scope: &Scope<'a>,
        context: Context,
        binder: Option<&Binder>,
    ) -> Scope<'a> {
        let frames = vec![
            Frame::Input(InputFrame { input }),
            Frame::BoundName(BoundNameFrame {
                input,
                bound_name: bound_name(binder),
            }),
        ];
        scope.enter(&self.plan, context, frames)
    }

    /// Keep the value a written binder names, so that `type_of(binder)` gives
    /// its type.
    fn record_binder(&mut self, binder: Option<&Binder>, bound: NodeId) {
        if let Some(binder) = binder {
            self.built.insert(binder.id, bound);
        }
    }

    /// A struct, of a struct literal, a projection or a function argument: one
    /// struct per row of the context of `scope`, with a growing output frame
    /// in which each field sees the fields before it. The caller pushes the
    /// frames of what the struct is applied to: for a projection, an input
    /// frame for the element and a `BoundNameFrame` binding it; for a function
    /// argument, input frames and a `BoundNameFrame`; for a struct literal,
    /// nothing (docs/implementation/scope.md). `*` expands the fields of the
    /// innermost bound value, what `it` or the binder names.
    ///
    /// A field's type is its value's type under the context's list levels: in
    /// context `(K,)`, a field `name: text @ (K,)` has type `text`, and a
    /// nested field `orders: {...} @ (K, B)` has type `{...} @ (B,)`.
    ///
    /// A struct without fields is one `{}`, lifted to the context as a literal
    /// is. The struct and its lift come from `span`, the struct's.
    ///
    /// Returns the struct's node and, per output field, the span of the field
    /// that produced it.
    fn visit_struct(
        &mut self,
        fields: &[Field],
        scope: &Scope<'a>,
        span: Span,
    ) -> Result<(NodeId, HashMap<String, Span>), NqlError> {
        let output_frame = OutputFrame::default();
        let field_scope = scope.push(&self.plan, vec![Frame::Output(output_frame.clone())]);
        let mut out = StructFields {
            context: scope.context().cardinality(&self.plan),
            frame: output_frame,
            fields: Vec::new(),
            seen: HashSet::new(),
            spans: HashMap::new(),
        };

        for field in fields {
            match field {
                Field::Star(star) => self.expand_star(star, scope, &mut out)?,
                Field::Named(named) => {
                    if out.seen.contains(&named.name) {
                        let message = format!("duplicate field {}", py_repr_str(&named.name));
                        return Err(annotation_error(message, named.span));
                    }
                    let node = self.visit(&named.expr, &field_scope)?;
                    out.add(&self.plan, &named.name, node, named.span);
                }
            }
        }

        let struct_ = self.finish_struct(&out, scope.context(), span);
        Ok((struct_, out.spans))
    }

    /// `*` is `f: it.f` for each field `f` of the bound value.
    fn expand_star(
        &mut self,
        star: &ast::Star,
        scope: &Scope<'a>,
        out: &mut StructFields,
    ) -> Result<(), NqlError> {
        let Some(bound_frame) = innermost_bound_frame(scope) else {
            return Err(annotation_error("'*' has nothing to expand", star.span));
        };
        let bound = bound_frame.input;
        let ElementKind::Struct(star_struct) = self.output_type(bound).element_kind() else {
            return Err(annotation_error("'*' needs a struct to expand", star.span));
        };
        let names: Vec<String> = star_struct.fields.iter().map(|f| f.name.clone()).collect();
        for name in names {
            if out.seen.contains(&name) {
                continue;
            }
            let access = self.field_access(bound, &name);
            self.set_default_span(access, star.span);
            out.add(&self.plan, &name, access, star.span);
        }
        Ok(())
    }

    /// The node of the struct whose fields are `out`.
    fn finish_struct(&mut self, out: &StructFields, context: Context, span: Span) -> NodeId {
        let fields = out.frame.entries();

        // A struct without fields has nothing to give its rows.
        if fields.is_empty() {
            let (kind, output_type) = NodeKind::empty_struct();
            let empty_struct = self.add_node(kind, output_type);
            self.set_default_span(empty_struct, span);
            return self.lift_to_context(empty_struct, 0, context, span);
        }

        let struct_type = NqlType {
            kind: Kind::Struct(StructType {
                fields: out.fields.clone(),
            }),
            optional: false,
        };
        let output_type = struct_type.wrap(&out.context);
        let struct_ = self.add_node(NodeKind::Struct { fields }, output_type);
        self.set_default_span(struct_, span);
        struct_
    }
}

/// A primitive type that is not optional.
fn scalar_type(primitive: PrimitiveType) -> NqlType {
    NqlType {
        kind: Kind::Primitive(primitive),
        optional: false,
    }
}

/// An axis with an alignment minted as `minted`.
fn fresh_axis(minted: Minted, optional: bool) -> Axis {
    Axis {
        alignment: Alignment::new(Origin::Minted(minted)),
        optional,
    }
}

/// Why `node`'s name is not found in `scope`.
fn unresolved_name(node: &ast::NameRef, scope: &Scope<'_>) -> NqlError {
    // `resolve` finds `it` only in the innermost bound-name frame, and only
    // when that frame binds `it`. If such a frame encloses the name, its
    // binder has another name, which takes the place of `it`.
    if node.name == IT
        && let Some(binder_name) = innermost_bound_name(scope)
    {
        let message = format!(
            "'it' is not bound here: the binder {} takes its place",
            py_repr_str(binder_name)
        );
        return annotation_error(message, node.span);
    }
    let message = format!("name {} not in scope", py_repr_str(&node.name));
    annotation_error(message, node.span)
}

/// A projection step being built.
struct Step<'a> {
    /// The projection's input.
    input: NodeId,
    /// The length of the context.
    depth: usize,
    /// Whether the step skips null elements.
    skips_null: bool,
    /// Where its value is built.
    element_scope: Scope<'a>,
}

/// The fields of a struct being built.
struct StructFields {
    /// The context the struct has one row per.
    context: Cardinality,
    /// The frame the fields see each other in: each field's node, in order.
    frame: OutputFrame,
    /// Each field's type, under the context.
    fields: Vec<FieldDef>,
    seen: HashSet<String>,
    /// The span of the field that produced each output field.
    spans: HashMap<String, Span>,
}

impl StructFields {
    fn add(&mut self, plan: &Plan, name: &str, node: NodeId, span: Span) {
        let field_type = relative_field_type(plan.output_type(node), &self.context);
        self.fields.push(FieldDef {
            name: name.to_string(),
            field_type,
        });
        self.seen.insert(name.to_string());
        self.spans.insert(name.to_string(), span);
        self.frame.push(name, node);
    }
}

/// A call of a function as the builder builds it. It gives each of
/// `parameters` its argument, built in `scope` when the function asks for it;
/// `span` is the call's.
struct BuilderCall<'b, 'a, 'e> {
    builder: &'b mut Builder<'a>,
    parameters: &'e ParameterList,
    /// The argument the call gives for each parameter, by name.
    given: HashMap<&'e str, &'e Expression>,
    span: Span,
    scope: &'e Scope<'a>,
    /// Per argument applied so far, the span of the field that produced each
    /// output field.
    function_spans: HashMap<String, HashMap<String, Span>>,
}

impl<'b, 'a, 'e> BuilderCall<'b, 'a, 'e> {
    fn new(
        builder: &'b mut Builder<'a>,
        parameters: &'e ParameterList,
        positional: &[&'e Expression],
        named: &'e [NamedArgument],
        scope: &'e Scope<'a>,
        span: Span,
    ) -> BuilderCall<'b, 'a, 'e> {
        let positional_names = parameters
            .iter()
            .filter(|p| p.passed_by == PassedBy::Position)
            .map(|p| p.name);
        let mut given: HashMap<&'e str, &'e Expression> =
            positional_names.zip(positional.iter().copied()).collect();
        assert!(
            given.len() == positional.len(),
            "the call's parameters do not take its positional arguments"
        );
        let named = named.iter().map(|a| (a.name.as_str(), &*a.expr));
        given.extend(named);
        BuilderCall {
            builder,
            parameters,
            given,
            span,
            scope,
            function_spans: HashMap::new(),
        }
    }

    /// The parameter the call binds that is called `name`.
    fn parameter(&self, name: &str) -> &'e Parameter<()> {
        self.parameters
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("the call binds no parameter '{name}'"))
    }

    /// The struct `struct_`, built once per element of `to`: in the context of
    /// `to`, an input frame for the element, then, given `it`, one over `it`,
    /// paired with the same rows. `*` expands the last, and the binder names
    /// it. Also gives the node the binder names.
    fn build_argument(
        &mut self,
        struct_: &ast::Struct,
        to: NodeId,
        it: Option<NodeId>,
    ) -> Result<(NodeId, NodeId, HashMap<String, Span>), NqlError> {
        let mut frames = vec![Frame::Input(InputFrame { input: to })];
        if let Some(it) = it {
            frames.push(Frame::Input(InputFrame { input: it }));
        }
        // The struct's input: the element, or the `it` given.
        let input = it.unwrap_or(to);
        frames.push(Frame::BoundName(BoundNameFrame {
            input,
            bound_name: bound_name(struct_.binder.as_ref()),
        }));
        let context = Context {
            input: Some(to),
            depth: self.builder.depth_of(to),
        };
        let argument_scope = self.scope.enter(&self.builder.plan, context, frames);
        let (value, spans) =
            self.builder
                .visit_struct(&struct_.fields, &argument_scope, struct_.span)?;
        assert!(
            self.builder.output_type(value).cardinality()
                == self.builder.output_type(to).cardinality(),
            "a function argument's struct is not one per element of what it is applied to"
        );
        Ok((value, input, spans))
    }
}

impl Call for BuilderCall<'_, '_, '_> {
    fn span(&self) -> Span {
        self.span
    }

    fn context(&self) -> Cardinality {
        self.scope.context().cardinality(&self.builder.plan)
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

    fn argument(&mut self, name: &str) -> Result<Argument, NqlError> {
        let expression = self.given[name];
        let node = self.builder.visit(expression, self.scope)?;
        Ok(Argument {
            node,
            span: expression.span(),
        })
    }

    fn lift(&mut self, producer: NodeId, donor: NodeId, span: Span) -> NodeId {
        self.builder.lift_operand(producer, donor, span)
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
        let parameter = self.parameter(name);
        let uses_default = self.uses_default_argument(name);
        let default;
        let struct_ = if uses_default {
            assert!(
                parameter.default == Some(DefaultArgument::AllFields),
                "parameter '{name}' left out has no default `{{*}}`"
            );
            default = all_fields(self.span);
            &default
        } else {
            match self.given[name] {
                Expression::Struct(struct_) => struct_,
                other => {
                    let example = parameter.example.expect("a named parameter has an example");
                    let message = format!("'{name}:' must be a struct, e.g. {name}: {example}");
                    return Err(annotation_error(message, other.span()));
                }
            }
        };
        let (value, input, spans) = self.build_argument(struct_, to, it)?;
        if let Some(it) = it {
            // `it` spans its first read and, when the struct does not read it,
            // the struct.
            self.builder.set_default_span(it, struct_.span);
        }
        if !uses_default {
            // A given argument has a type to show. A default is synthesized
            // for this call only, so it is not recorded.
            self.builder.built.insert(struct_.id, value);
            self.builder.record_binder(struct_.binder.as_ref(), input);
        }
        self.function_spans.insert(name.to_string(), spans);
        Ok(value)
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

/// The struct `{*}` a call that leaves out an argument gets, at the call's
/// span. Its nodes are synthetic: the builder never records them.
fn all_fields(span: Span) -> ast::Struct {
    let star = Field::Star(ast::Star::new(AstId::SYNTHETIC, span));
    ast::Struct::new(AstId::SYNTHETIC, span, vec![star], None)
}
