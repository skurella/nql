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
//! - A name reference or literal whose value is at a shorter context than its
//!   own is wrapped in a `Lift` over the context's input; a binary operator
//!   lifts an operand that is one value per row to the other operand. No
//!   other node lifts.
//!
//! Each visit, and each list function's `build`, checks what the query could
//! get wrong about a node before it builds that node, so a node's own
//! invariants (`Plan::add`) never report a user's error. (`group` builds its
//! key before checking the key's names: the key's errors come first, and its
//! node does not depend on them.)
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

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::error::{ErrorKind, NqlError};
use crate::plan::arguments::bind_arguments;
use crate::plan::catalog::{Conversion, SchemaCatalog, TypeCatalog};
use crate::plan::functions::{
    choose_signature, Argument, Call, FunctionCatalog, NoSignature, OpSignature, Parameter, Scoping,
};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::scope::{
    innermost_bound_frame, innermost_bound_name, resolve, BoundNameFrame, Context, Frame,
    InputFrame, OutputFrame, Resolution, Scope,
};
use crate::plan::slots::slots;
use crate::syntax::ast::{
    self, AstId, Binder, Bracket, Expression, Field, StructProjection, ValueProjection, IT,
};
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;
use crate::types::cardinality::{prefix, same_cardinality, Alignment, Axis, Cardinality, Minted};
use crate::types::element::{Element, FieldDef, StructType};
use crate::types::ty::{
    common_type, effective_field_type, is_optional_at, present_at, relative_field_type,
    same_element, struct_element, NqlType,
};
use crate::types::value::LiteralForm;

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

fn unsupported_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Unsupported, message, span)
}

/// What a built query leaves for tooling and the executor: the plan, its
/// root, the node built for each AST node, and the source span of each node.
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

pub struct Builder<'a> {
    catalog: &'a SchemaCatalog,
    functions: &'a FunctionCatalog,
    type_catalog: &'a dyn TypeCatalog,
    plan: Plan,
    /// The node for every AST node visited so far, and for a given function
    /// argument (`group`'s `by:`) its projection.
    built: HashMap<AstId, NodeId>,
    /// Source span for each node: the first AST node that produced it, or for
    /// nodes the builder adds itself (lifts, group keys, `*` reads) the source
    /// they stand for.
    spans: Vec<Option<Span>>,
    /// The read of each field of each producer built so far: one node per
    /// producer and field (`field_access`). An early optimization, for more
    /// concise unoptimized plans; correctness does not need it.
    field_accesses: HashMap<(NodeId, String), NodeId>,
    /// The nodes a function passed to `apply_argument` as `to` and `it`. The
    /// builder gives a function's nodes the call's span only after its `build`
    /// returns, so while the argument is applied these nodes may have no span
    /// yet. A call nested in the argument must not give them its own span.
    argument_inputs: HashSet<NodeId>,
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
            argument_inputs: HashSet::new(),
        }
    }

    /// Builds the plan of `node`.
    pub fn build(mut self, node: &Expression) -> Result<Built, NqlError> {
        let root = self.visit(node, &Scope::root())?;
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
            Expression::StructProjection(StructProjection { struct_, .. }) => {
                let source = Self::dot_source(scope);
                self.struct_projection(struct_, source, scope)?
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

    /// The query text of `node` itself: a bracket or struct projection is its
    /// own `[...]` / `.{...}`, not its input.
    fn own_span(node: &Expression) -> Span {
        match node {
            Expression::Bracket(bracket) => bracket.suffix_span,
            Expression::StructProjection(projection) => projection.suffix_span,
            other => other.span(),
        }
    }

    /// A literal is one value, lifted to the context `K` with zip depth 0:
    /// the same value in every row.
    fn visit_literal(&mut self, node: &ast::Literal, scope: &Scope) -> NodeId {
        let (output_type, value) = match node.form {
            LiteralForm::Bool => (
                NqlType::new(Element::bool(), Vec::new(), false),
                node.value.clone(),
            ),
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
    fn visit_dot(&mut self, node: &ast::Dot, scope: &Scope) -> Result<NodeId, NqlError> {
        let source = self.visit(&node.source, scope)?;
        let context_depth = scope.context().cardinality().len();
        let is_list = self.ty(source).cardinality.len() > context_depth;
        let body_context = self.step_context(
            source,
            if is_list {
                context_depth + 1
            } else {
                context_depth
            },
            node.source.span(),
        );
        // The step written with the dot needs a source it supports.
        self.check_step_input(source, scope.context(), node.source.span())?;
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

        // The operand must be a list in each row of `K`, of a kind filters
        // support.
        if self.ty(operand).cardinality.len() <= context_depth {
            return Err(annotation_error(
                "filter requires a list, but what it follows is a single value",
                node.operand.span(),
            ));
        }
        self.check_step_input(operand, scope.context(), node.operand.span())?;

        // Build the predicate once per element.
        let predicate_context = self.step_context(operand, context_depth + 1, node.operand.span());
        self.filter(node, operand, scope, predicate_context)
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

    /// The context of what is built once per row of `input`'s cardinality up
    /// to `depth`, `input` being written at `span`: a dot's body or a filter
    /// predicate. Its input is `input` when that is all of its cardinality,
    /// and otherwise a donor, a projection without fields at that
    /// cardinality, one `{}` per row, so each field of the element is a list.
    fn step_context(&mut self, input: NodeId, depth: usize, span: Span) -> Context {
        let cardinality = &self.ty(input).cardinality;
        if depth == cardinality.len() {
            return Context::of(&self.plan, input);
        }
        let donor_cardinality = cardinality[..depth].to_vec();
        let donor = self.add_node(
            NodeKind::Projection {
                fields: Vec::new(),
                input: Some(input),
            },
            NqlType::new(
                Element::Struct(StructType::new(Vec::new())),
                donor_cardinality,
                false,
            ),
        );
        self.set_default_span(donor, span);
        Context::of(&self.plan, donor)
    }

    /// The step `.name` applied to `obj`.
    fn visit_field_access(
        &mut self,
        node: &ast::FieldAccess,
        obj: NodeId,
    ) -> Result<NodeId, NqlError> {
        let Element::Struct(obj_struct) = &self.ty(obj).element else {
            return Err(annotation_error(
                "cannot access field on non-struct type",
                node.span,
            ));
        };
        if !obj_struct.has_field(&node.name) {
            return Err(annotation_error(
                format!("no field {}", py_repr_str(&node.name)),
                node.span,
            ));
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
        let producer_type = self.ty(producer);
        let producer_struct = struct_element(producer_type);
        let output_type =
            effective_field_type(&producer_struct.get_field(field_name).ty, producer_type);
        let access = self.add_node(
            NodeKind::FieldAccess {
                producer,
                field_name: field_name.to_string(),
            },
            output_type,
        );
        self.field_accesses.insert(key, access);
        access
    }

    /// Both operands start with the context `K`. At least one must be at
    /// exactly `K`, one value per row; it is lifted to the other. Two operands
    /// that are both lists in each row are a type error: which of their
    /// elements pair is not decided by their cardinalities.
    ///
    /// The operator's signature is chosen by the operands' element types
    /// (`choose_signature`), and an operand it converts gets an implicit cast
    /// before the lift, so it is converted once per row of `K`; a literal or
    /// name lifted to `K` where it is read is cast after that lift.
    fn visit_binary_expr(
        &mut self,
        node: &ast::BinaryExpr,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let left = self.visit(&node.left, scope)?;
        let right = self.visit(&node.right, scope)?;
        let left_type = self.ty(left).clone();
        let right_type = self.ty(right).clone();
        let operator = self.functions.binary_operator(&node.op);
        let choice = match choose_signature(
            &operator.signatures,
            &[left_type.element.clone(), right_type.element.clone()],
            self.type_catalog,
        ) {
            Err(NoSignature::NoneFits) => {
                return Err(annotation_error(
                    format!("operator '{}' not supported for these types", node.op),
                    node.span,
                ));
            }
            Err(NoSignature::Tie) => {
                return Err(annotation_error(
                    format!(
                        "operator '{}' is ambiguous for these types: \
                         several signatures need the same number of conversions",
                        node.op
                    ),
                    node.span,
                ));
            }
            Ok(choice) => choice,
        };
        let signature = OpSignature::new(operator.clone(), choice.index);
        let [left_conversion, right_conversion]: [Option<Conversion>; 2] = choice
            .conversions
            .try_into()
            .expect("a binary signature converts two operands");
        let depth = scope.context().cardinality().len();
        assert!(same_cardinality(
            prefix(&left_type.cardinality, depth),
            scope.context().cardinality()
        ));
        assert!(same_cardinality(
            prefix(&right_type.cardinality, depth),
            scope.context().cardinality()
        ));
        let left_is_list = left_type.cardinality.len() > depth;
        let right_is_list = right_type.cardinality.len() > depth;
        if left_is_list && right_is_list {
            return Err(annotation_error(
                format!(
                    "operator '{}' cannot be applied between two lists; \
                     write it inside a value projection, e.g. items.(count * price)",
                    node.op
                ),
                node.span,
            ));
        }
        let cardinality = if left_is_list {
            left_type.cardinality.clone()
        } else {
            right_type.cardinality.clone()
        };
        // Each operand the signature converts is cast first, so one that is
        // lifted below is converted once per row of the context.
        let converted_left = self.converted(left, left_conversion.as_ref(), node.left.span());
        let converted_right = self.converted(right, right_conversion.as_ref(), node.right.span());
        // The shorter operand is one value per row of the context: pair it
        // with those rows.
        let lifted_left = self.lift_operand(converted_left, converted_right, node.left.span());
        let lifted_right = self.lift_operand(converted_right, lifted_left, node.right.span());
        // A null operand gives null. The lifted operands share their axes, so
        // only the element can differ.
        let optional = self.ty(lifted_left).optional || self.ty(lifted_right).optional;
        let result = signature.signature().result.clone();
        Ok(self.add_node(
            NodeKind::BinaryExpr {
                signature,
                left: lifted_left,
                right: lifted_right,
            },
            NqlType::new(Element::Primitive(result), cardinality, optional),
        ))
    }

    fn visit_unary_expr(
        &mut self,
        node: &ast::UnaryExpr,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let operand_type = self.ty(operand).clone();
        let operator = self.functions.unary_operator(&node.op);
        let choice = match choose_signature(
            &operator.signatures,
            std::slice::from_ref(&operand_type.element),
            self.type_catalog,
        ) {
            Err(NoSignature::NoneFits) => {
                return Err(annotation_error(
                    format!("unary '{}' not supported for this type", node.op),
                    node.span,
                ));
            }
            Err(NoSignature::Tie) => {
                return Err(annotation_error(
                    format!(
                        "unary '{}' is ambiguous for this type: \
                         several signatures need the same number of conversions",
                        node.op
                    ),
                    node.span,
                ));
            }
            Ok(choice) => choice,
        };
        let signature = OpSignature::new(operator.clone(), choice.index);
        let [conversion]: [Option<Conversion>; 1] = choice
            .conversions
            .try_into()
            .expect("a unary signature converts one operand");
        let converted_operand = self.converted(operand, conversion.as_ref(), node.operand.span());
        let result = signature.signature().result.clone();
        Ok(self.add_node(
            NodeKind::UnaryExpr {
                signature,
                operand: converted_operand,
            },
            NqlType::new(
                Element::Primitive(result),
                operand_type.cardinality.clone(),
                operand_type.optional,
            ),
        ))
    }

    /// `x ?? fallback` (docs/language/resolving-optional-values.md): per row
    /// of the context `K`, `x` is optional, and the fallback has `x`'s element
    /// type, or one side's element converts to the other's by a conversion
    /// declared implicit, and that side is cast. The result is optional where
    /// the fallback is.
    fn visit_coalesce(&mut self, node: &ast::Coalesce, scope: &Scope) -> Result<NodeId, NqlError> {
        let mut value = self.visit(&node.value, scope)?;
        let mut fallback = self.visit(&node.fallback, scope)?;
        let value_type = self.ty(value).clone();
        let fallback_type = self.ty(fallback).clone();
        let depth = scope.context().cardinality().len();

        // The value must be optional per row of the context.
        if !is_optional_at(&value_type, depth) {
            return Err(annotation_error(
                "'??' needs an optional value on its left",
                node.value.span(),
            ));
        }

        let mismatch = || {
            annotation_error(
                "'??' fallback must have the type of the value on its left",
                node.fallback.span(),
            )
        };
        let value_is_list = value_type.cardinality.len() > depth;
        let fallback_is_list = fallback_type.cardinality.len() > depth;

        // One value and a list never match.
        if value_is_list != fallback_is_list {
            return Err(mismatch());
        }

        // Two lists: the result would need a fresh alignment, not implemented
        // yet.
        if value_is_list {
            return Err(unsupported_error(
                "'??' on lists is not supported yet",
                node.span,
            ));
        }

        // The element: the same on both sides, or the side whose element
        // converts to the other's by an implicit conversion is cast.
        let value_element = &value_type.element;
        let fallback_element = &fallback_type.element;
        if !same_element(value_element, fallback_element) {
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
        let output_type = NqlType::new(
            self.ty(fallback).element.clone(),
            value_type.cardinality.clone(),
            fallback_type.optional,
        );
        Ok(self.add_node(NodeKind::Coalesce { value, fallback }, output_type))
    }

    /// `x!`: `x`, optional per row of the context `K`, made present there.
    fn visit_assert_present(
        &mut self,
        node: &ast::AssertPresent,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        let operand = self.visit(&node.operand, scope)?;
        let depth = scope.context().cardinality().len();
        if !is_optional_at(self.ty(operand), depth) {
            return Err(annotation_error(
                "'!' needs an optional value",
                node.operand.span(),
            ));
        }
        let output_type = present_at(self.ty(operand), depth);
        Ok(self.add_node(NodeKind::AssertPresent { operand, depth }, output_type))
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
        let (projection, _) = self.visit_struct(&node.fields, scope)?;
        Ok(projection)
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
        let list_axis = Axis::new(Alignment::minted(Minted::Literal), false);
        let mut cardinality: Cardinality = context.to_vec();
        cardinality.push(list_axis);
        cardinality.extend(common.cardinality.iter().cloned());
        Ok(self.add_node(
            NodeKind::ListLiteral {
                elements,
                depth: context.len(),
            },
            NqlType::new(common.element, cardinality, common.optional),
        ))
    }

    /// A name is paired with the rows of the context of the frame it resolves
    /// in, and broadcast over the rest of the current context `K`
    /// (docs/implementation/lifts.md). Its value, stored at cardinality `c` in
    /// a frame whose context has length `d`, is at `K` followed by `c[d:]`
    /// here; when `d` is shorter than `K` it is lifted with zip depth `d`.
    fn visit_name_ref(&mut self, node: &ast::NameRef, scope: &Scope) -> Result<NodeId, NqlError> {
        let Some((resolution, zip_depth)) = resolve(&self.plan, self.catalog, scope, &node.name)
        else {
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
            ));
        };
        // The value where it is stored, lifted to the current context.
        let stored = match resolution {
            Resolution::InputField {
                producer,
                field_name,
            } => self.field_access(producer, &field_name),
            Resolution::Node(node) => node,
            Resolution::Catalog(name) => {
                let output_type = self
                    .catalog
                    .get_type(&name)
                    .expect("a resolved catalog name has a type")
                    .clone();
                self.add_node(NodeKind::Scan { key: name }, output_type)
            }
        };
        assert!(zip_depth <= scope.context().cardinality().len());
        assert!(zip_depth <= self.ty(stored).cardinality.len());
        self.set_default_span(stored, node.span);
        Ok(self.lift_to_context(stored, zip_depth, scope.context(), node.span))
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
        self.lift(stored, input, zip_depth, span)
    }

    /// `operand` cast by `conversion` (`cast`), or `operand` itself where a
    /// signature takes it as it is.
    fn converted(
        &mut self,
        operand: NodeId,
        conversion: Option<&Conversion>,
        span: Span,
    ) -> NodeId {
        match conversion {
            None => operand,
            Some(conversion) => self.cast(operand, conversion, span),
        }
    }

    /// `operand` converted by `conversion`, an implicit cast whose source is
    /// `span`, the operand as the query writes it at this use. The cast keeps
    /// the operand's axes, and its element is optional where the operand's is.
    fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId {
        let operand_type = self.ty(operand);
        let output_type = NqlType::new(
            Element::Primitive(conversion.target.clone()),
            operand_type.cardinality.clone(),
            operand_type.optional,
        );
        let cast = self.add_node(
            NodeKind::Cast {
                operand,
                conversion: conversion.clone(),
                cast_if: false,
            },
            output_type,
        );
        self.set_span(cast, span);
        cast
    }

    /// `operand` lifted to `other` when it is shorter: it is one value per row
    /// of the context, so it is zipped with all its axes.
    fn lift_operand(&mut self, operand: NodeId, other: NodeId, span: Span) -> NodeId {
        let operand_depth = self.ty(operand).cardinality.len();
        if operand_depth >= self.ty(other).cardinality.len() {
            return operand;
        }
        self.lift(operand, other, operand_depth, span)
    }

    /// `producer` zipped with the first `zip_depth` axes of `donor` and
    /// broadcast over the rest; its source is `span`.
    fn lift(&mut self, producer: NodeId, donor: NodeId, zip_depth: usize, span: Span) -> NodeId {
        let producer_type = self.ty(producer);
        let mut output_cardinality = self.ty(donor).cardinality.clone();
        output_cardinality.extend(producer_type.cardinality[zip_depth..].iter().cloned());
        // A lift repeats values: the element is optional where the producer's is.
        let output_type = NqlType::new(
            producer_type.element.clone(),
            output_cardinality,
            producer_type.optional,
        );
        let lift = self.add_node(
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
            },
            output_type,
        );
        self.set_span(lift, span);
        lift
    }

    /// A call resolves its name before its arguments, so the first unknown
    /// function in source order is reported. The arguments are checked against
    /// the function's parameters (`bind_arguments`) before any is visited. The
    /// function then types the call and builds its node
    /// (`ListFunction::build`), asking for each argument when it needs it; the
    /// builder builds it in the scoping its parameter declares.
    fn visit_call(&mut self, node: &ast::Call, scope: &Scope) -> Result<NodeId, NqlError> {
        // Resolve the function.
        let Some(function) = self.functions.function(&node.name) else {
            return Err(annotation_error(
                format!("unknown function {}", py_repr_str(&node.name)),
                node.span,
            ));
        };
        let arguments = bind_arguments(node, function.as_ref())?;
        let mut parameters: HashMap<&'static str, Parameter> = HashMap::new();
        for parameter in function.positional_parameters() {
            parameters.insert(parameter.name, *parameter);
        }
        for named in function.named_parameters() {
            parameters.insert(named.parameter.name, named.parameter);
        }
        // The parameters the call gives an argument for: the positional ones
        // and the named ones it writes. Every other argument is a default.
        let mut given_parameters: HashSet<String> = HashSet::new();
        for parameter in function.positional_parameters() {
            given_parameters.insert(parameter.name.to_string());
        }
        for named_arg in &node.named_args {
            given_parameters.insert(named_arg.name.clone());
        }

        // Every node built before the call has a span, except those that an
        // enclosing call is still building, which reach this call only through
        // `apply_argument`'s `to` and `it`.
        let built_before_call: HashSet<NodeId> = self
            .spans
            .iter()
            .enumerate()
            .filter(|(_, span)| span.is_some())
            .map(|(index, _)| NodeId(index as u32))
            .chain(self.argument_inputs.iter().copied())
            .collect();

        let given_arguments: Vec<(String, AstId)> = given_parameters
            .iter()
            .map(|name| (name.clone(), arguments[name.as_str()].id()))
            .collect();
        let mut call = BuilderCall {
            builder: self,
            node,
            scope,
            arguments,
            parameters,
            given_parameters,
            function_spans: HashMap::new(),
        };
        let result = function.build(&mut call)?;

        // The nodes the function built that no query text produced, such as
        // its own node, span the call.
        self.give_call_span(result, node.span, &built_before_call);
        // Every given argument is built, so its errors are reported and it has
        // a type to show.
        for (name, id) in &given_arguments {
            assert!(
                self.built.contains_key(id),
                "argument {name:?} was not built"
            );
        }
        Ok(result)
    }

    /// Gives a call's span to the nodes its function built that have none. It
    /// visits the call's result and, through slots, the nodes it reads, but
    /// neither visits nor goes through the nodes in `built_before_call`: nodes
    /// that had a span before the call's function ran, and nodes an enclosing
    /// call's function is still building, which get that call's span when it
    /// returns. Nodes given a span during the call, such as its arguments'
    /// projections, are still visited.
    fn give_call_span(&mut self, result: NodeId, span: Span, built_before_call: &HashSet<NodeId>) {
        let mut visited: HashSet<NodeId> = HashSet::new();
        let mut stack = vec![result];
        while let Some(node) = stack.pop() {
            if built_before_call.contains(&node) || !visited.insert(node) {
                continue;
            }
            self.set_default_span(node, span);
            stack.extend(slots(self.plan.kind(node)).into_iter().map(|s| s.child));
        }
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
        let input_cardinality = &input_type.cardinality;
        let depth = context.cardinality().len();

        self.record_binder(node.binder.as_ref(), input);
        let predicate_scope = self.element_scope(input, scope, context, node.binder.as_ref());
        let predicate = self.visit(&node.expr, &predicate_scope)?;
        let predicate_type = self.ty(predicate);
        // The predicate starts with the context's axes; it must be one bool
        // per row of them, not a list per row.
        if predicate_type.cardinality.len() != depth {
            return Err(annotation_error(
                "filter predicate has incompatible cardinality: it's a list for each element",
                node.expr.span(),
            ));
        }
        if predicate_type.element != Element::bool() {
            return Err(annotation_error(
                "filter predicate must be bool",
                node.expr.span(),
            ));
        }
        if predicate_type.optional {
            return Err(annotation_error(
                "filter predicate must be bool, not bool?",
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
            NqlType::new(input_type.element.clone(), cardinality, input_type.optional),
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

    /// The step `.{...}`: `struct_` applied to `input`, the source of the dot
    /// whose body it starts, once per row of the context of `scope`, the dot's
    /// body.
    fn struct_projection(
        &mut self,
        struct_: &ast::Struct,
        input: NodeId,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        self.record_binder(struct_.binder.as_ref(), input);
        let frames = vec![
            Frame::Input(InputFrame { input }),
            Frame::BoundName(BoundNameFrame::bound(input, struct_.binder.as_ref())),
        ];
        let struct_scope = scope.push(&self.plan, frames);
        let (projection, _) = self.visit_struct(&struct_.fields, &struct_scope)?;
        Ok(projection)
    }

    /// The step `.(expr)`, typed like one struct projection field
    /// (docs/language/projection.md): `expr` is visited once per row of the
    /// context of `scope`, the body of the dot whose source is `input`, so its
    /// type starts with that context's cardinality. There is no node to
    /// assemble a struct: the value per element is its node.
    fn value_projection(
        &mut self,
        node: &ValueProjection,
        input: NodeId,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        self.record_binder(node.binder.as_ref(), input);
        let element_scope =
            self.element_scope(input, scope, scope.context().clone(), node.binder.as_ref());
        self.visit(&node.expr, &element_scope)
    }

    /// The input of a step, a dot's source or a filter's operand, built in
    /// `context`, is one steps support yet: no axis of `context` is optional,
    /// the input is not optional there (the list along the next axis, or the
    /// value when there is none), and no list inside its immediate elements is
    /// optional. Skipping null, and binding `it` to each optional inner list
    /// (docs/language/optional-values.md), are not supported yet. A list that
    /// is not optional may have optional elements; the step binds each as it
    /// is.
    fn check_step_input(
        &self,
        input: NodeId,
        context: &Context,
        span: Span,
    ) -> Result<(), NqlError> {
        let input_type = self.ty(input);
        let depth = context.cardinality().len();
        if context.cardinality().iter().any(|axis| axis.optional)
            || is_optional_at(input_type, depth)
        {
            return Err(unsupported_error(
                "steps on an optional value are not supported yet",
                span,
            ));
        }
        let inner = input_type.cardinality.get(depth + 1..).unwrap_or(&[]);
        if inner.iter().any(|axis| axis.optional) {
            return Err(unsupported_error(
                "steps on a list of optional lists are not supported yet",
                span,
            ));
        }
        Ok(())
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
    /// Fields are stored relative to the context by dropping its axes: in
    /// context `(K,)`, a field `name: text @ (K,)` stores as `text @ ()`, and
    /// a nested field `orders: {...} @ (K, B)` as `{...} @ (B,)`.
    ///
    /// Returns the struct's projection and, per output field, the span of the
    /// field that produced it.
    fn visit_struct(
        &mut self,
        fields: &[Field],
        scope: &Scope,
    ) -> Result<(NodeId, HashMap<String, Span>), NqlError> {
        let input_cardinality: Cardinality = scope.context().cardinality().to_vec();
        let projection_input = if input_cardinality.is_empty() {
            None
        } else {
            scope.context().input
        };

        let output_frame = OutputFrame::new();
        let field_scope = scope.push(&self.plan, vec![Frame::Output(output_frame.clone())]);
        let mut out_fields: Vec<FieldDef> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut spans: HashMap<String, Span> = HashMap::new();

        for field in fields {
            match field {
                Field::Star(star) => {
                    // `*` is `f: it.f` for each field `f` of the bound value.
                    let Some(bound_frame) = innermost_bound_frame(scope) else {
                        return Err(annotation_error("'*' has nothing to expand", star.span));
                    };
                    let bound_input = bound_frame.input;
                    let Element::Struct(star_struct) = self.ty(bound_input).element.clone() else {
                        return Err(annotation_error("'*' needs a struct to expand", star.span));
                    };
                    for field_def in &star_struct.fields {
                        if seen.contains(&field_def.name) {
                            continue;
                        }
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
                }
                Field::Named(named) => {
                    if seen.contains(&named.name) {
                        return Err(annotation_error(
                            format!("duplicate field {}", py_repr_str(&named.name)),
                            named.span,
                        ));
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

        let output_type = NqlType::new(
            Element::Struct(StructType::new(out_fields)),
            input_cardinality,
            false,
        );
        let projection = self.add_node(
            NodeKind::Projection {
                fields: output_frame.entries(),
                input: projection_input,
            },
            output_type,
        );
        Ok((projection, spans))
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

/// The call as `ListFunction::build` sees it (Python's inner `_Call`).
struct BuilderCall<'c, 'a> {
    builder: &'c mut Builder<'a>,
    node: &'c ast::Call,
    scope: &'c Scope,
    arguments: HashMap<&'static str, Cow<'c, Expression>>,
    parameters: HashMap<&'static str, Parameter>,
    given_parameters: HashSet<String>,
    /// Per function argument applied so far, the span of the field that
    /// produced each output field.
    function_spans: HashMap<String, HashMap<String, Span>>,
}

impl Call for BuilderCall<'_, '_> {
    fn span(&self) -> Span {
        self.node.span
    }

    fn context(&self) -> Cardinality {
        self.scope.context().cardinality().to_vec()
    }

    fn type_catalog(&self) -> &dyn TypeCatalog {
        self.builder.type_catalog
    }

    fn uses_default_argument(&self, name: &str) -> bool {
        !self.given_parameters.contains(name)
    }

    fn argument(&mut self, name: &str) -> Result<Argument, NqlError> {
        assert!(self.parameters[name].scoping == Scoping::Value);
        let argument = &self.arguments[name];
        let span = argument.span();
        let node = self.builder.visit(argument, self.scope)?;
        Ok(Argument { node, span })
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
        let parameter = self.parameters[name];
        assert!(parameter.scoping == Scoping::Function);
        self.builder.argument_inputs.insert(to);
        if let Some(it) = it {
            self.builder.argument_inputs.insert(it);
        }
        let argument = &self.arguments[name];
        let Expression::Struct(struct_) = &**argument else {
            return Err(annotation_error(
                format!(
                    "'{name}:' must be a struct, e.g. {name}: {}",
                    parameter.example
                ),
                argument.span(),
            ));
        };
        // Applied to each element of `to`, in the context of `to`: an input
        // frame for the element then, given `it`, one over `it`, paired with
        // the same rows. `*` expands the last, and the binder names it.
        let mut frames = vec![Frame::Input(InputFrame { input: to })];
        if let Some(it) = it {
            frames.push(Frame::Input(InputFrame { input: it }));
        }
        // The struct's input: the element, or the `it` given.
        let struct_input = it.unwrap_or(to);
        frames.push(Frame::BoundName(BoundNameFrame::bound(
            struct_input,
            struct_.binder.as_ref(),
        )));
        let context = Context::of(&self.builder.plan, to);
        let argument_scope = self.scope.enter(&self.builder.plan, context, frames);
        let (projection, spans) = self
            .builder
            .visit_struct(&struct_.fields, &argument_scope)?;
        self.builder.set_default_span(projection, struct_.span);
        if let Some(it) = it {
            // `it` spans its first read and, when the struct does not read
            // it, the struct.
            self.builder.set_default_span(it, struct_.span);
        }
        if self.given_parameters.contains(name) {
            // A given argument has a type to show. A default is synthesized
            // for this call only, so it is not recorded.
            self.builder.built.insert(struct_.id, projection);
            self.builder
                .record_binder(struct_.binder.as_ref(), struct_input);
        }
        self.function_spans.insert(name.to_string(), spans);
        Ok(projection)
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
