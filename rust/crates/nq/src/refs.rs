//! The names a query writes, to open only the sources it names.

use std::collections::HashSet;

use nql::syntax::ast::{Expression, Field, Struct};

/// What a query mentions.
#[derive(Clone, Debug, Default)]
pub struct Refs {
    /// Bare names, which may be sources or named queries.
    pub names: HashSet<String>,
    /// Field steps, which with the names may be links.
    pub steps: HashSet<String>,
    /// Whether a struct has `*`.
    pub star: bool,
}

impl Refs {
    /// Whether `name` is written anywhere, as a name or a step.
    pub fn mentions(&self, name: &str) -> bool {
        self.names.contains(name) || self.steps.contains(name)
    }

    fn struct_(&mut self, node: &Struct) {
        for field in &node.fields {
            match field {
                Field::Named(named) => self.add(&named.expr),
                Field::Star(_) => self.star = true,
            }
        }
    }

    pub fn add(&mut self, expression: &Expression) {
        use Expression::*;
        match expression {
            Literal(_) => {}
            NameRef(node) => {
                self.names.insert(node.name.clone());
            }
            FieldAccess(node) => {
                self.steps.insert(node.name.clone());
            }
            Struct(node) => self.struct_(node),
            ListLiteral(node) => node.elements.iter().for_each(|e| self.add(e)),
            Dot(node) => {
                self.add(&node.source);
                self.add(&node.body);
            }
            Bracket(node) => {
                self.add(&node.operand);
                self.add(&node.expr);
            }
            StructProjection(node) => self.struct_(&node.struct_),
            ValueProjection(node) => self.add(&node.expr),
            BinaryExpr(node) => {
                self.add(&node.left);
                self.add(&node.right);
            }
            UnaryExpr(node) => self.add(&node.operand),
            Call(node) => {
                node.args.iter().for_each(|e| self.add(e));
                node.named_args.iter().for_each(|a| self.add(&a.expr));
            }
            Pipe(node) => {
                self.add(&node.input);
                self.add(&node.body);
            }
            Coalesce(node) => {
                self.add(&node.value);
                self.add(&node.fallback);
            }
            AssertPresent(node) => self.add(&node.operand),
            Cast(node) => {
                self.add(&node.operand);
                self.add(&node.target);
            }
            Slice(node) => {
                self.add(&node.operand);
                node.from.iter().for_each(|e| self.add(e));
                node.to.iter().for_each(|e| self.add(e));
            }
            Lambda(node) => self.add(&node.body),
        }
    }
}
