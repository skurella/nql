//! The AST, as `python/nql/planner/ast.py`: one struct per Python class,
//! `Expression` and `Field` the unions. Every node has the `AstId` the
//! parser assigned, its `Span`, and its depth (1 + its deepest child's), which
//! the parser limits to `MAX_DEPTH`.

use crate::syntax::span::Span;
use crate::types::decimal::Decimal;
use crate::types::value::{LiteralForm, Value};

/// The reserved name of the innermost bound input.
pub const IT: &str = "it";

/// The deepest AST the parser builds; a deeper query is a parse error.
pub const MAX_DEPTH: u32 = 256;

/// The identity of a node. The parser numbers its nodes in construction
/// order; a node the builder synthesizes has `SYNTHETIC` and is never recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AstId(pub u32);

impl AstId {
    pub const SYNTHETIC: AstId = AstId(u32::MAX);
}

fn depth_over<'a>(children: impl IntoIterator<Item = &'a u32>) -> u32 {
    1 + children.into_iter().copied().max().unwrap_or(0)
}

/// A scalar literal: int, float, text or bool. `value` is `Int`, `Float`,
/// `Text` or `Bool`, as `form` says.
#[derive(Clone, Debug)]
pub struct Literal {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub value: Value,
    pub form: LiteralForm,
    /// A float literal's value as written, where a decimal holds it: `value`
    /// is the nearest float.
    pub exact: Option<Decimal>,
}

impl Literal {
    pub fn new(id: AstId, span: Span, value: Value, form: LiteralForm) -> Literal {
        Literal {
            id,
            span,
            depth: 1,
            value,
            form,
            exact: None,
        }
    }
}

/// A `name: expr` field of a struct.
#[derive(Clone, Debug)]
pub struct NamedField {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub name: String,
    pub expr: Box<Expression>,
}

impl NamedField {
    pub fn new(id: AstId, span: Span, name: String, expr: Expression) -> NamedField {
        NamedField {
            id,
            span,
            depth: depth_over([&expr.depth()]),
            name,
            expr: Box::new(expr),
        }
    }
}

/// The `*` field of a struct.
#[derive(Clone, Debug)]
pub struct Star {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
}

impl Star {
    pub fn new(id: AstId, span: Span) -> Star {
        Star { id, span, depth: 1 }
    }
}

#[derive(Clone, Debug)]
pub enum Field {
    Named(NamedField),
    Star(Star),
}

impl Field {
    pub fn id(&self) -> AstId {
        match self {
            Field::Named(n) => n.id,
            Field::Star(s) => s.id,
        }
    }
    pub fn span(&self) -> Span {
        match self {
            Field::Named(n) => n.span,
            Field::Star(s) => s.span,
        }
    }
    pub fn depth(&self) -> u32 {
        match self {
            Field::Named(n) => n.depth,
            Field::Star(s) => s.depth,
        }
    }
}

/// A struct `{[binder] fields}`.
#[derive(Clone, Debug)]
pub struct Struct {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub fields: Vec<Field>,
    pub binder: Option<Binder>,
}

impl Struct {
    pub fn new(id: AstId, span: Span, fields: Vec<Field>, binder: Option<Binder>) -> Struct {
        let depths: Vec<u32> = fields.iter().map(Field::depth).collect();
        Struct {
            id,
            span,
            depth: depth_over(&depths),
            fields,
            binder,
        }
    }
}

/// A list literal `[e1, e2, ...]`.
#[derive(Clone, Debug)]
pub struct ListLiteral {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub elements: Vec<Expression>,
}

impl ListLiteral {
    pub fn new(id: AstId, span: Span, elements: Vec<Expression>) -> ListLiteral {
        let depths: Vec<u32> = elements.iter().map(Expression::depth).collect();
        ListLiteral {
            id,
            span,
            depth: depth_over(&depths),
            elements,
        }
    }
}

/// `source.body`.
#[derive(Clone, Debug)]
pub struct Dot {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub source: Box<Expression>,
    pub body: Box<Expression>,
}

impl Dot {
    pub fn new(id: AstId, span: Span, source: Expression, body: Expression) -> Dot {
        Dot {
            id,
            span,
            depth: depth_over([&source.depth(), &body.depth()]),
            source: Box::new(source),
            body: Box::new(body),
        }
    }
}

/// The step `.name`.
#[derive(Clone, Debug)]
pub struct FieldAccess {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub name: String,
}

impl FieldAccess {
    pub fn new(id: AstId, span: Span, name: String) -> FieldAccess {
        FieldAccess {
            id,
            span,
            depth: 1,
            name,
        }
    }
}

/// An infix expression; `op` is the source operator symbol (`+`, `and`, `<=`, ...).
#[derive(Clone, Debug)]
pub struct BinaryExpr {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub op: String,
    pub left: Box<Expression>,
    pub right: Box<Expression>,
}

impl BinaryExpr {
    pub fn new(
        id: AstId,
        span: Span,
        op: String,
        left: Expression,
        right: Expression,
    ) -> BinaryExpr {
        BinaryExpr {
            id,
            span,
            depth: depth_over([&left.depth(), &right.depth()]),
            op,
            left: Box::new(left),
            right: Box::new(right),
        }
    }
}

/// An operator with one operand: prefix `-` and `not`, and postfix `?`.
#[derive(Clone, Debug)]
pub struct UnaryExpr {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub op: String,
    pub operand: Box<Expression>,
}

impl UnaryExpr {
    pub fn new(id: AstId, span: Span, op: String, operand: Expression) -> UnaryExpr {
        UnaryExpr {
            id,
            span,
            depth: depth_over([&operand.depth()]),
            op,
            operand: Box::new(operand),
        }
    }
}

/// `name =>`.
#[derive(Clone, Debug)]
pub struct Binder {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub name: String,
}

impl Binder {
    pub fn new(id: AstId, span: Span, name: String) -> Binder {
        Binder {
            id,
            span,
            depth: 1,
            name,
        }
    }
}

/// `operand::target` (`cast_if` false) or `operand::?target` (`cast_if`
/// true): a cast of the operand to the type `target` names.
#[derive(Clone, Debug)]
pub struct Cast {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub operand: Box<Expression>,
    pub target: Box<Expression>,
    pub cast_if: bool,
}

impl Cast {
    pub fn new(
        id: AstId,
        span: Span,
        operand: Expression,
        target: Expression,
        cast_if: bool,
    ) -> Cast {
        Cast {
            id,
            span,
            depth: depth_over([&operand.depth(), &target.depth()]),
            operand: Box::new(operand),
            target: Box::new(target),
            cast_if,
        }
    }
}

/// A postfix bracket `operand[expr]`.
#[derive(Clone, Debug)]
pub struct Bracket {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub operand: Box<Expression>,
    pub expr: Box<Expression>,
    /// The bracket's own text, `[...]`, without its operand.
    pub suffix_span: Span,
    pub binder: Option<Binder>,
}

impl Bracket {
    pub fn new(
        id: AstId,
        span: Span,
        operand: Expression,
        expr: Expression,
        suffix_span: Span,
        binder: Option<Binder>,
    ) -> Bracket {
        Bracket {
            id,
            span,
            depth: depth_over([&operand.depth(), &expr.depth()]),
            operand: Box::new(operand),
            expr: Box::new(expr),
            suffix_span,
            binder,
        }
    }
}

/// A `name: expr` argument of a call.
#[derive(Clone, Debug)]
pub struct NamedArgument {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub name: String,
    pub expr: Box<Expression>,
}

impl NamedArgument {
    pub fn new(id: AstId, span: Span, name: String, expr: Expression) -> NamedArgument {
        NamedArgument {
            id,
            span,
            depth: depth_over([&expr.depth()]),
            name,
            expr: Box::new(expr),
        }
    }
}

/// A prefix function call `name(args, named: args)`.
#[derive(Clone, Debug)]
pub struct Call {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub name: String,
    pub args: Vec<Expression>,
    pub named_args: Vec<NamedArgument>,
}

impl Call {
    pub fn new(
        id: AstId,
        span: Span,
        name: String,
        args: Vec<Expression>,
        named_args: Vec<NamedArgument>,
    ) -> Call {
        let depths: Vec<u32> = args
            .iter()
            .map(Expression::depth)
            .chain(named_args.iter().map(|a| a.depth))
            .collect();
        Call {
            id,
            span,
            depth: depth_over(&depths),
            name,
            args,
            named_args,
        }
    }
}

/// A bare identifier used as an expression.
#[derive(Clone, Debug)]
pub struct NameRef {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub name: String,
}

impl NameRef {
    pub fn new(id: AstId, span: Span, name: String) -> NameRef {
        NameRef {
            id,
            span,
            depth: 1,
            name,
        }
    }
}

/// `input | [binder] body`.
#[derive(Clone, Debug)]
pub struct Pipe {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub input: Box<Expression>,
    pub body: Box<Expression>,
    pub binder: Option<Binder>,
}

impl Pipe {
    pub fn new(
        id: AstId,
        span: Span,
        input: Expression,
        body: Expression,
        binder: Option<Binder>,
    ) -> Pipe {
        Pipe {
            id,
            span,
            depth: depth_over([&input.depth(), &body.depth()]),
            input: Box::new(input),
            body: Box::new(body),
            binder,
        }
    }
}

/// The step `.{<fields>}`.
#[derive(Clone, Debug)]
pub struct StructProjection {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub struct_: Struct,
    /// The struct projection's own text, `.{...}`.
    pub suffix_span: Span,
}

impl StructProjection {
    pub fn new(id: AstId, span: Span, struct_: Struct, suffix_span: Span) -> StructProjection {
        StructProjection {
            id,
            span,
            depth: depth_over([&struct_.depth]),
            struct_,
            suffix_span,
        }
    }
}

/// The step `.([binder] expr)`.
#[derive(Clone, Debug)]
pub struct ValueProjection {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub expr: Box<Expression>,
    /// The value projection's own text, `.(...)`.
    pub suffix_span: Span,
    pub binder: Option<Binder>,
}

impl ValueProjection {
    pub fn new(
        id: AstId,
        span: Span,
        expr: Expression,
        suffix_span: Span,
        binder: Option<Binder>,
    ) -> ValueProjection {
        ValueProjection {
            id,
            span,
            depth: depth_over([&expr.depth()]),
            expr: Box::new(expr),
            suffix_span,
            binder,
        }
    }
}

/// `value ?? fallback`.
#[derive(Clone, Debug)]
pub struct Coalesce {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub value: Box<Expression>,
    pub fallback: Box<Expression>,
}

impl Coalesce {
    pub fn new(id: AstId, span: Span, value: Expression, fallback: Expression) -> Coalesce {
        Coalesce {
            id,
            span,
            depth: depth_over([&value.depth(), &fallback.depth()]),
            value: Box::new(value),
            fallback: Box::new(fallback),
        }
    }
}

/// `operand!`.
#[derive(Clone, Debug)]
pub struct AssertPresent {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub operand: Box<Expression>,
}

impl AssertPresent {
    pub fn new(id: AstId, span: Span, operand: Expression) -> AssertPresent {
        AssertPresent {
            id,
            span,
            depth: depth_over([&operand.depth()]),
            operand: Box::new(operand),
        }
    }
}

/// `binder => body` as an argument of a call: `recurse`'s step.
#[derive(Clone, Debug)]
pub struct Lambda {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub binder: Binder,
    pub body: Box<Expression>,
}

impl Lambda {
    pub fn new(id: AstId, span: Span, binder: Binder, body: Expression) -> Lambda {
        Lambda {
            id,
            span,
            depth: depth_over([&body.depth()]),
            binder,
            body: Box::new(body),
        }
    }
}

/// A postfix slice `operand[from:to]`, either bound of which may be left out.
#[derive(Clone, Debug)]
pub struct Slice {
    pub id: AstId,
    pub span: Span,
    pub depth: u32,
    pub operand: Box<Expression>,
    pub from: Option<Box<Expression>>,
    pub to: Option<Box<Expression>>,
    /// The slice's own text, `[...]`, without its operand.
    pub suffix_span: Span,
}

impl Slice {
    pub fn new(
        id: AstId,
        span: Span,
        operand: Expression,
        from: Option<Expression>,
        to: Option<Expression>,
        suffix_span: Span,
    ) -> Slice {
        let depths: Vec<u32> = [Some(&operand), from.as_ref(), to.as_ref()]
            .into_iter()
            .flatten()
            .map(Expression::depth)
            .collect();
        Slice {
            id,
            span,
            depth: depth_over(&depths),
            operand: Box::new(operand),
            from: from.map(Box::new),
            to: to.map(Box::new),
            suffix_span,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Expression {
    Literal(Literal),
    Struct(Struct),
    ListLiteral(ListLiteral),
    Dot(Dot),
    Bracket(Bracket),
    FieldAccess(FieldAccess),
    StructProjection(StructProjection),
    ValueProjection(ValueProjection),
    BinaryExpr(BinaryExpr),
    UnaryExpr(UnaryExpr),
    Call(Call),
    NameRef(NameRef),
    Pipe(Pipe),
    Coalesce(Coalesce),
    AssertPresent(AssertPresent),
    Cast(Cast),
    Slice(Slice),
    Lambda(Lambda),
}

macro_rules! each_expression {
    ($self:expr, $n:ident => $body:expr) => {
        match $self {
            Expression::Literal($n) => $body,
            Expression::Struct($n) => $body,
            Expression::ListLiteral($n) => $body,
            Expression::Dot($n) => $body,
            Expression::Bracket($n) => $body,
            Expression::FieldAccess($n) => $body,
            Expression::StructProjection($n) => $body,
            Expression::ValueProjection($n) => $body,
            Expression::BinaryExpr($n) => $body,
            Expression::UnaryExpr($n) => $body,
            Expression::Call($n) => $body,
            Expression::NameRef($n) => $body,
            Expression::Pipe($n) => $body,
            Expression::Coalesce($n) => $body,
            Expression::AssertPresent($n) => $body,
            Expression::Cast($n) => $body,
            Expression::Slice($n) => $body,
            Expression::Lambda($n) => $body,
        }
    };
}

impl Expression {
    pub fn id(&self) -> AstId {
        each_expression!(self, n => n.id)
    }
    pub fn span(&self) -> Span {
        each_expression!(self, n => n.span)
    }
    pub fn depth(&self) -> u32 {
        each_expression!(self, n => n.depth)
    }
    pub fn set_span(&mut self, span: Span) {
        each_expression!(self, n => n.span = span)
    }
}

/// The field name a keyless field takes from `expr`, or `None` if it
/// implies none: `a` is `a` and a path takes its last step's name, so `a.b.c`
/// is `c`; `x.{...}`, `x[p]`, `x!` and `x::T` keep the name of `x`.
/// Anything else names nothing, `it` included.
pub fn implied_name(expr: &Expression) -> Option<&str> {
    let named = |name: &&str| *name != IT;
    match expr {
        Expression::NameRef(n) => Some(n.name.as_str()).filter(named),
        Expression::FieldAccess(f) => Some(f.name.as_str()).filter(named),
        Expression::AssertPresent(a) => implied_name(&a.operand),
        Expression::Bracket(b) => implied_name(&b.operand),
        Expression::Cast(c) => implied_name(&c.operand),
        Expression::Slice(s) => implied_name(&s.operand),
        Expression::Dot(d) => match step_name(&d.body) {
            StepName::Kept => implied_name(&d.source),
            StepName::Field(name) => Some(name).filter(named),
            StepName::Lost => None,
        },
        _ => None,
    }
}

/// What a dot's body does to the name of what it follows.
enum StepName<'a> {
    /// Struct projections and brackets keep it.
    Kept,
    /// A field step gives its own.
    Field(&'a str),
    /// A value projection gives none.
    Lost,
}

fn step_name(body: &Expression) -> StepName<'_> {
    match body {
        Expression::StructProjection(_) => StepName::Kept,
        Expression::FieldAccess(f) => StepName::Field(&f.name),
        Expression::ValueProjection(_) => StepName::Lost,
        Expression::Bracket(b) => step_name(&b.operand),
        Expression::Slice(s) => step_name(&s.operand),
        Expression::AssertPresent(a) => step_name(&a.operand),
        Expression::Cast(c) => step_name(&c.operand),
        Expression::Dot(d) => match step_name(&d.body) {
            StepName::Kept => step_name(&d.source),
            name => name,
        },
        // The depth limit replaces a too deep body by a placeholder leaf (an
        // int literal); the error recorded for it comes first, so the name no
        // longer matters.
        Expression::Literal(l) if l.form == LiteralForm::Int && l.value == Value::Int(0) => {
            StepName::Lost
        }
        _ => panic!("a dot's body is made of steps, brackets and dots, not {body:?}"),
    }
}
