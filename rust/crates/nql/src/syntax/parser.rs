//! The parser: `parse(source)` builds the AST with the lalrpop grammar over
//! the lexer, and writes errors as `python/nql/planner/parser.py` does.
//!
//! As Lark runs its transformer after the whole parse, an error of an action
//! (an `it` name, a keyless field without a name, an integer or text literal
//! that cannot be read, a query nested too deeply) is recorded, not raised:
//! the first in post-order is raised only once the parse succeeds.

use crate::syntax::names;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

use lalrpop_util::ParseError;

use crate::error::{ErrorKind, NqlError};
use crate::syntax::ast::*;
use crate::syntax::lexer::{LexError, LexState, Lexer, Tok};
use crate::syntax::pychar::{py_isspace, py_repr_str};
use crate::syntax::span::Span;
use crate::types::value::{LiteralForm, Value};

lalrpop_util::lalrpop_mod!(
    #[allow(clippy::all, unused, dead_code)]
    grammar,
    "/syntax/grammar.rs"
);

/// The state of one parse, read by the grammar's actions.
pub struct Ctx {
    next_id: Cell<u32>,
    error: RefCell<Option<NqlError>>,
}

fn parse_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Parse, message, span)
}

impl Ctx {
    fn new() -> Ctx {
        Ctx {
            next_id: Cell::new(0),
            error: RefCell::new(None),
        }
    }

    fn id(&self) -> AstId {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        AstId(id)
    }

    /// Record an error unless an earlier one (in post-order) is recorded.
    fn record(&self, error: NqlError) {
        let mut slot = self.error.borrow_mut();
        if slot.is_none() {
            *slot = Some(error);
        }
    }

    /// Whether a node over children of this depth would be deeper than the
    /// limit; if so, record the error.
    fn too_deep(&self, span: Span, children_depth: u32) -> bool {
        if children_depth < MAX_DEPTH {
            return false;
        }
        self.record(parse_error("expression nested too deeply", span));
        true
    }

    /// The leaf that takes the place of a node the depth limit dropped.
    fn placeholder(&self, span: Span) -> Expression {
        Expression::Literal(Literal::new(
            self.id(),
            span,
            Value::Int(0),
            LiteralForm::Int,
        ))
    }

    fn max_depth<'a>(children: impl IntoIterator<Item = &'a Expression>) -> u32 {
        children
            .into_iter()
            .map(Expression::depth)
            .max()
            .unwrap_or(0)
    }

    // Leaves.

    pub fn int_literal(&self, span: Span, text: &str) -> Expression {
        let value = match text.parse::<i64>() {
            Ok(n) => n,
            Err(_) => {
                self.record(parse_error("integer literal out of range", span));
                0
            }
        };
        Expression::Literal(Literal::new(
            self.id(),
            span,
            Value::Int(value),
            LiteralForm::Int,
        ))
    }

    pub fn float_literal(&self, span: Span, text: &str) -> Expression {
        let value: f64 = text.parse().expect("a FLOAT token is a float");
        let mut literal = Literal::new(self.id(), span, Value::Float(value), LiteralForm::Float);
        literal.exact = text.parse().ok();
        Expression::Literal(literal)
    }

    pub fn text_literal(&self, span: Span, raw: &str) -> Expression {
        let value = match decode_text(raw) {
            Ok(text) => text,
            Err(message) => {
                self.record(parse_error(message, span));
                String::new()
            }
        };
        Expression::Literal(Literal::new(
            self.id(),
            span,
            Value::Text(Arc::from(value)),
            LiteralForm::Text,
        ))
    }

    pub fn bool_literal(&self, span: Span, value: bool) -> Expression {
        Expression::Literal(Literal::new(
            self.id(),
            span,
            Value::Bool(value),
            LiteralForm::Bool,
        ))
    }

    /// The name `written` stands for.
    fn name<'n>(&self, written: &'n str, span: Span) -> Cow<'n, str> {
        let name = names::unquoted(written);
        if name.is_empty() {
            self.record(parse_error("a name cannot be empty", span));
        }
        name
    }

    pub fn name_ref(&self, span: Span, name: &str) -> Expression {
        let name = self.name(name, span);
        Expression::NameRef(NameRef::new(self.id(), span, name.to_string()))
    }

    pub fn binder(&self, span: Span, name: &str) -> Binder {
        let name = self.name(name, span);
        Binder::new(self.id(), span, name.to_string())
    }

    pub fn star(&self, span: Span) -> Field {
        Field::Star(Star::new(self.id(), span))
    }

    pub fn field_access(&self, span: Span, name: &str) -> Expression {
        let name = self.name(name, span);
        Expression::FieldAccess(FieldAccess::new(self.id(), span, name.to_string()))
    }

    // Fields, structs, lists, calls.

    fn reject_it(&self, name: &str, name_span: Span, what: &str) {
        if name == IT {
            self.record(parse_error(
                format!("'it' is a reserved word and cannot name {what}"),
                name_span,
            ));
        }
    }

    pub fn named_field(&self, span: Span, name: &str, name_span: Span, expr: Expression) -> Field {
        let name = self.name(name, name_span);
        self.reject_it(&name, name_span, "a field");
        let expr = if self.too_deep(span, expr.depth()) {
            self.placeholder(span)
        } else {
            expr
        };
        Field::Named(NamedField::new(self.id(), span, name.to_string(), expr))
    }

    pub fn keyless_field(&self, span: Span, expr: Expression) -> Field {
        let name = match implied_name(&expr) {
            Some(name) => name.to_string(),
            None => {
                self.record(parse_error(
                    "could not infer the name of the field; give it a name, e.g. {n: ...}",
                    span,
                ));
                String::new()
            }
        };
        let expr = if self.too_deep(span, expr.depth()) {
            self.placeholder(span)
        } else {
            expr
        };
        Field::Named(NamedField::new(self.id(), span, name, expr))
    }

    pub fn struct_(&self, span: Span, binder: Option<Binder>, fields: Vec<Field>) -> Struct {
        let depth = fields.iter().map(Field::depth).max().unwrap_or(0);
        let fields = if self.too_deep(span, depth) {
            Vec::new()
        } else {
            fields
        };
        Struct::new(self.id(), span, fields, binder)
    }

    pub fn struct_expr(&self, value: Struct) -> Expression {
        Expression::Struct(value)
    }

    pub fn list_literal(&self, span: Span, elements: Vec<Expression>) -> Expression {
        let elements = if self.too_deep(span, Self::max_depth(&elements)) {
            Vec::new()
        } else {
            elements
        };
        Expression::ListLiteral(ListLiteral::new(self.id(), span, elements))
    }

    pub fn named_argument(
        &self,
        span: Span,
        name: &str,
        name_span: Span,
        expr: Expression,
    ) -> NamedArgument {
        let name = self.name(name, name_span);
        self.reject_it(&name, name_span, "an argument");
        let expr = if self.too_deep(span, expr.depth()) {
            self.placeholder(span)
        } else {
            expr
        };
        NamedArgument::new(self.id(), span, name.to_string(), expr)
    }

    pub fn call(&self, span: Span, name: &str, name_span: Span, args: Vec<CallArg>) -> Expression {
        let name = self.name(name, name_span);
        self.reject_it(&name, name_span, "a function");
        let mut positional = Vec::new();
        let mut named = Vec::new();
        for arg in args {
            match arg {
                CallArg::Positional(e) => positional.push(e),
                CallArg::Named(n) => named.push(n),
            }
        }
        let depth = positional
            .iter()
            .map(Expression::depth)
            .chain(named.iter().map(|n| n.depth))
            .max()
            .unwrap_or(0);
        if self.too_deep(span, depth) {
            positional.clear();
            named.clear();
        }
        Expression::Call(Call::new(
            self.id(),
            span,
            name.to_string(),
            positional,
            named,
        ))
    }

    // Operators.

    pub fn binary(&self, span: Span, op: &str, left: Expression, right: Expression) -> Expression {
        if self.too_deep(span, left.depth().max(right.depth())) {
            return self.placeholder(span);
        }
        Expression::BinaryExpr(BinaryExpr::new(
            self.id(),
            span,
            op.to_string(),
            left,
            right,
        ))
    }

    pub fn unary(&self, span: Span, op: &str, operand: Expression) -> Expression {
        if self.too_deep(span, operand.depth()) {
            return self.placeholder(span);
        }
        Expression::UnaryExpr(UnaryExpr::new(self.id(), span, op.to_string(), operand))
    }

    pub fn coalesce(&self, span: Span, value: Expression, fallback: Expression) -> Expression {
        if self.too_deep(span, value.depth().max(fallback.depth())) {
            return self.placeholder(span);
        }
        Expression::Coalesce(Coalesce::new(self.id(), span, value, fallback))
    }

    pub fn assert_present(&self, span: Span, operand: Expression) -> Expression {
        if self.too_deep(span, operand.depth()) {
            return self.placeholder(span);
        }
        Expression::AssertPresent(AssertPresent::new(self.id(), span, operand))
    }

    pub fn cast(
        &self,
        span: Span,
        operand: Expression,
        target: Expression,
        cast_if: bool,
    ) -> Expression {
        if self.too_deep(span, operand.depth().max(target.depth())) {
            return self.placeholder(span);
        }
        Expression::Cast(Cast::new(self.id(), span, operand, target, cast_if))
    }

    pub fn pipe(
        &self,
        span: Span,
        input: Expression,
        binder: Option<Binder>,
        body: Expression,
    ) -> Expression {
        if self.too_deep(span, input.depth().max(body.depth())) {
            return self.placeholder(span);
        }
        Expression::Pipe(Pipe::new(self.id(), span, input, body, binder))
    }

    // Postfix.

    /// Move the start of `node`'s span to `start`, and that of each dot,
    /// bracket and step of the body under it, but not of what a step or a
    /// bracket's expression contains. A placeholder is a leaf.
    fn span_from(node: &mut Expression, start: usize) {
        let span = node.span();
        node.set_span(Span::new(start, span.end));
        match node {
            Expression::Dot(dot) => {
                Self::span_from(&mut dot.source, start);
                Self::span_from(&mut dot.body, start);
            }
            Expression::Bracket(bracket) => Self::span_from(&mut bracket.operand, start),
            Expression::Slice(slice) => Self::span_from(&mut slice.operand, start),
            _ => {}
        }
    }

    pub fn dot(&self, span: Span, source: Expression, mut body: Expression) -> Expression {
        if self.too_deep(span, source.depth().max(body.depth())) {
            return self.placeholder(span);
        }
        Self::span_from(&mut body, span.start);
        Expression::Dot(Dot::new(self.id(), span, source, body))
    }

    pub fn bracket(
        &self,
        span: Span,
        operand: Expression,
        open_bracket: usize,
        binder: Option<Binder>,
        expr: Expression,
    ) -> Expression {
        if self.too_deep(span, operand.depth().max(expr.depth())) {
            return self.placeholder(span);
        }
        let suffix_span = Span::new(open_bracket, span.end);
        Expression::Bracket(Bracket::new(
            self.id(),
            span,
            operand,
            expr,
            suffix_span,
            binder,
        ))
    }

    pub fn slice(
        &self,
        span: Span,
        operand: Expression,
        open_bracket: usize,
        from: Option<Expression>,
        to: Option<Expression>,
    ) -> Expression {
        let depth = Self::max_depth(
            [Some(&operand), from.as_ref(), to.as_ref()]
                .into_iter()
                .flatten(),
        );
        if self.too_deep(span, depth) {
            return self.placeholder(span);
        }
        let suffix_span = Span::new(open_bracket, span.end);
        Expression::Slice(Slice::new(self.id(), span, operand, from, to, suffix_span))
    }

    pub fn lambda(&self, span: Span, binder: Binder, body: Expression) -> Expression {
        if self.too_deep(span, body.depth()) {
            return self.placeholder(span);
        }
        Expression::Lambda(Lambda::new(self.id(), span, binder, body))
    }

    pub fn struct_projection(&self, span: Span, struct_: Struct) -> Expression {
        let struct_ = if self.too_deep(span, struct_.depth) {
            Struct::new(struct_.id, struct_.span, Vec::new(), None)
        } else {
            struct_
        };
        Expression::StructProjection(StructProjection::new(self.id(), span, struct_, span))
    }

    pub fn value_projection(
        &self,
        span: Span,
        binder: Option<Binder>,
        expr: Expression,
    ) -> Expression {
        if self.too_deep(span, expr.depth()) {
            return self.placeholder(span);
        }
        Expression::ValueProjection(ValueProjection::new(self.id(), span, expr, span, binder))
    }
}

/// An argument of a call, before its parts are told apart.
pub enum CallArg {
    Positional(Expression),
    Named(NamedArgument),
}

/// The value of a text literal, as `ast.literal_eval` decodes the token
/// (quotes included), except that what Python crashes on or leaves a lone
/// surrogate for is an error.
pub fn decode_text(raw: &str) -> Result<String, &'static str> {
    const INVALID: &str = "invalid escape in text literal";
    let inner = &raw[1..raw.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' | '\0' => return Err("invalid character in text literal"),
            '\\' => {}
            _ => {
                out.push(c);
                continue;
            }
        }
        let Some(escape) = chars.next() else {
            unreachable!("a token does not end in an odd run of backslashes")
        };
        match escape {
            '\r' => {}
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'a' => out.push('\u{7}'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'v' => out.push('\u{b}'),
            '0'..='7' => {
                let mut value = escape.to_digit(8).expect("octal digit");
                for _ in 0..2 {
                    match chars.peek().and_then(|d| d.to_digit(8)) {
                        Some(digit) => {
                            value = value * 8 + digit;
                            chars.next();
                        }
                        None => break,
                    }
                }
                out.push(char::from_u32(value).expect("octal escapes are below U+0200"));
            }
            'x' | 'u' | 'U' => {
                let count = match escape {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let mut value = 0u32;
                for _ in 0..count {
                    let digit = chars.next().and_then(|d| d.to_digit(16)).ok_or(INVALID)?;
                    value = value * 16 + digit;
                }
                out.push(char::from_u32(value).ok_or(INVALID)?);
            }
            'N' => return Err("unsupported escape \\N{...}"),
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    Ok(out)
}

fn line_column(chars: &[char], offset: usize) -> String {
    let before = &chars[..offset.min(chars.len())];
    let line = before.iter().filter(|c| **c == '\n').count() + 1;
    let line_start = before
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |at| at + 1);
    format!("line {line}, column {}", offset - line_start + 1)
}

/// Parse a query into its AST.
pub fn parse(source: &str) -> Result<Expression, NqlError> {
    if source.trim_matches(py_isspace).is_empty() {
        return Err(parse_error("empty input", Span::new(0, 0)));
    }
    let ctx = Ctx::new();
    let state = LexState::default();
    let lexer = Lexer::new(source, &state);
    let result = grammar::StartParser::new().parse(&ctx, lexer);
    let chars: Vec<char> = source.chars().collect();
    let at = |span: Span, summary: String| {
        parse_error(
            format!("{summary} at {}", line_column(&chars, span.start)),
            span,
        )
    };
    let unexpected_token = |l: usize, r: usize| {
        let text: String = chars[l..r].iter().collect();
        at(
            Span::new(l, r),
            format!("unexpected token {}", py_repr_str(&text)),
        )
    };
    match result {
        Ok(expression) => match ctx.error.into_inner() {
            Some(error) => Err(error),
            None => Ok(expression),
        },
        Err(ParseError::UnrecognizedEof { .. }) => {
            if !state.any_token.get() {
                return Err(parse_error("empty input", Span::new(0, 0)));
            }
            let end = state.last_end.get();
            Err(at(
                Span::new(end, end),
                "unexpected end of input".to_string(),
            ))
        }
        Err(ParseError::UnrecognizedToken {
            token: (l, _, r), ..
        })
        | Err(ParseError::ExtraToken { token: (l, _, r) }) => Err(unexpected_token(l, r)),
        Err(ParseError::User { error }) => {
            let LexError { span, ch } = error;
            Err(at(
                span,
                format!("unexpected character {}", py_repr_str(&ch.to_string())),
            ))
        }
        Err(ParseError::InvalidToken { .. }) => unreachable!("the lexer reports its own errors"),
    }
}

/// The token kinds the grammar reads, for the unit tests of the lexer.
#[allow(dead_code)]
type _TokenCheck<'a> = Tok<'a>;
