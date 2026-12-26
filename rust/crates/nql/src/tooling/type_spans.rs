//! Every expression of a built AST with its source span and inferred type
//! (Python's `tooling/type_spans.py`).

use crate::plan::builder::Built;
use crate::syntax::ast::{AstId, Binder, Expression, Field};
use crate::syntax::span::Span;
use crate::types::ty::NqlType;

/// Every expression node of a built AST with its source span and inferred
/// type, in source order, outer spans before the spans inside them: in
/// `x.a.b`, `x.a.b`, `x.a`, `x`. A dot has no entry of its own: its last
/// step spans the same text with the same type. A named field
/// (`name: value`) and a named argument (`by: {...}`) also get an entry,
/// spanning name and value, with the value's type. A keyless field spans
/// only its value, which already has an entry, and a `*` field has none. A
/// binder's name (`c` in `x.(c => ...)`) gets the type of the value it
/// binds, the type `it` would have there.
pub fn typed_spans(root: &Expression, built: &Built) -> Vec<(Span, NqlType)> {
    let mut walker = SpanWalker {
        built,
        entries: Vec::new(),
    };
    walker.walk(root);
    let mut entries = walker.entries;
    // The walk visits a dot's source before its steps, which span more.
    entries.sort_by_key(|(span, _)| (span.start, std::cmp::Reverse(span.end)));
    entries
}

struct SpanWalker<'a> {
    built: &'a Built,
    entries: Vec<(Span, NqlType)>,
}

impl SpanWalker<'_> {
    fn push(&mut self, span: Span, id: AstId) {
        self.entries.push((span, self.built.type_of(id).clone()));
    }

    fn walk_binder(&mut self, binder: &Option<Binder>) {
        if let Some(binder) = binder {
            self.push(binder.span, binder.id);
        }
    }

    fn walk_field(&mut self, field: &Field) {
        match field {
            Field::Named(named) => {
                if named.span != named.expr.span() {
                    self.push(named.span, named.expr.id());
                }
                self.walk(&named.expr);
            }
            Field::Star(_) => {}
        }
    }

    fn walk(&mut self, node: &Expression) {
        if let Expression::Dot(dot) = node {
            self.walk(&dot.source);
            self.walk(&dot.body);
            return;
        }
        self.push(node.span(), node.id());
        match node {
            Expression::Literal(_) | Expression::NameRef(_) | Expression::FieldAccess(_) => {}
            Expression::Dot(_) => unreachable!("handled above"),
            Expression::Struct(s) => {
                self.walk_binder(&s.binder);
                for field in &s.fields {
                    self.walk_field(field);
                }
            }
            Expression::ListLiteral(l) => {
                for element in &l.elements {
                    self.walk(element);
                }
            }
            Expression::UnaryExpr(u) => self.walk(&u.operand),
            Expression::AssertPresent(a) => self.walk(&a.operand),
            Expression::Cast(c) => {
                self.walk(&c.operand);
                self.walk(&c.target);
            }
            Expression::BinaryExpr(b) => {
                self.walk(&b.left);
                self.walk(&b.right);
            }
            Expression::Coalesce(c) => {
                self.walk(&c.value);
                self.walk(&c.fallback);
            }
            Expression::StructProjection(p) => {
                self.walk_binder(&p.struct_.binder);
                for field in &p.struct_.fields {
                    self.walk_field(field);
                }
            }
            Expression::ValueProjection(p) => {
                self.walk_binder(&p.binder);
                self.walk(&p.expr);
            }
            Expression::Bracket(b) => {
                self.walk(&b.operand);
                self.walk_binder(&b.binder);
                self.walk(&b.expr);
            }
            Expression::Slice(s) => {
                self.walk(&s.operand);
                for bound in [&s.from, &s.to].into_iter().flatten() {
                    self.walk(bound);
                }
            }
            Expression::Lambda(l) => {
                self.walk_binder(&Some(l.binder.clone()));
                self.walk(&l.body);
            }
            Expression::Call(call) => {
                for arg in &call.args {
                    self.walk(arg);
                }
                for named in &call.named_args {
                    if named.span != named.expr.span() {
                        self.push(named.span, named.expr.id());
                    }
                    self.walk(&named.expr);
                }
            }
            Expression::Pipe(p) => {
                self.walk(&p.input);
                self.walk_binder(&p.binder);
                self.walk(&p.body);
            }
        }
    }
}
