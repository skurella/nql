//! The names a session adds at the root: the input, named queries, and the
//! types of packages.

use std::sync::Arc;

use super::{annotation_error, Builder};
use crate::error::NqlError;
use crate::package::Request;
use crate::plan::dynamic::is_dynamic;
use crate::plan::node::{NodeId, NodeKind};
use crate::plan::scope::{resolve, BoundNameFrame, Frame, InputFrame, Resolution, Scope};
use crate::syntax::ast::{self, Expression};
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;
use crate::types::element::Kind;
use crate::types::ty::list_depth;

impl Builder<'_> {
    /// The read of the source `name`.
    pub(super) fn scan(&mut self, name: &str) -> NodeId {
        let output_type = self
            .catalog
            .get_type(name)
            .expect("a resolved catalog name has a type")
            .clone();
        self.add_node(
            NodeKind::Scan {
                key: name.to_string(),
                request: Request::default(),
            },
            output_type,
        )
    }

    /// The scope a query starts in: the catalog, and with an input, `it` bound
    /// to it. An input that is one struct gives its fields and links as names,
    /// and in one that is one `dynamic` value, a name nothing else has is a
    /// field of it.
    pub(super) fn root_scope(&mut self) -> Scope {
        let scope = Scope::root();
        let Some(input) = self.catalog.input() else {
            return scope;
        };
        let scan = match self.input_scan {
            Some(scan) => scan,
            None => {
                let scan = self.scan(input);
                *self.input_scan.insert(scan)
            }
        };
        let mut frames = Vec::new();
        let ty = self.ty(scan);
        let is_struct = matches!(ty.kind, Kind::Struct(_));
        let one_dynamic = list_depth(ty) == 0 && is_dynamic(ty);
        if is_struct || one_dynamic {
            frames.push(Frame::Input(InputFrame { input: scan }));
        }
        frames.push(Frame::BoundName(BoundNameFrame::it(scan)));
        scope.push(&self.plan, frames)
    }

    /// The node of the named query `name`, named at `span`: the query built at
    /// the root, once.
    pub(super) fn named_query(
        &mut self,
        name: &str,
        query: Arc<Expression>,
        span: Span,
    ) -> Result<NodeId, NqlError> {
        if let Some(node) = self.queries.get(name) {
            return Ok(*node);
        }
        if self.expanding.iter().any(|other| other == name) {
            return Err(annotation_error(
                format!("the query {} refers to itself", py_repr_str(name)),
                span,
            ));
        }
        // The query's AST numbers its nodes from the start, and its spans are
        // of its own text: the nodes it adds get the name's span.
        let built = std::mem::take(&mut self.built);
        let in_target = std::mem::replace(&mut self.in_target, false);
        let first_new = self.spans.len();
        self.expanding.push(name.to_string());
        let scope = self.root_scope();
        let result = self.visit(&query, &scope);
        self.expanding.pop();
        self.built = built;
        self.in_target = in_target;
        for entry in &mut self.spans[first_new..] {
            *entry = Some(span);
        }
        let node = result.map_err(|error| {
            NqlError::new(
                error.kind,
                format!("in query {}: {}", py_repr_str(name), error.message),
                span,
            )
        })?;
        self.queries.insert(name.to_string(), node);
        Ok(node)
    }

    /// `package.type`, where `package` names nothing else: the type.
    pub(super) fn visit_package_type(
        &mut self,
        node: &ast::Dot,
        scope: &Scope,
    ) -> Result<Option<NodeId>, NqlError> {
        let (Expression::NameRef(package), Expression::FieldAccess(member)) =
            (&*node.source, &*node.body)
        else {
            return Ok(None);
        };
        if !self.type_catalog.is_namespace(&package.name) {
            return Ok(None);
        }
        let taken = resolve(
            &self.plan,
            self.catalog,
            self.type_catalog,
            scope,
            &package.name,
        );
        // A field a `dynamic` input may have does not hide a package's name,
        // and in a cast's target nothing does.
        if let Some((resolution, _)) = taken.filter(|_| !self.in_target) {
            let fallback = matches!(
                resolution,
                Resolution::InputField { producer, .. } if is_dynamic(self.ty(producer))
            );
            if !fallback {
                return Ok(None);
            }
        }
        let qualified = format!("{}.{}", package.name, member.name);
        let Some(primitive) = self.type_catalog.named(&qualified) else {
            return Err(annotation_error(
                format!(
                    "no type {} in package {}",
                    py_repr_str(&member.name),
                    py_repr_str(&package.name)
                ),
                member.span,
            ));
        };
        let literal = self.type_literal(&primitive);
        // One per row of the context, as a type written by its bare name is.
        let lifted = self.lift_to_context(literal, 0, scope.context(), node.span);
        self.record(&node.source, lifted);
        self.record(&node.body, lifted);
        Ok(Some(lifted))
    }
}
