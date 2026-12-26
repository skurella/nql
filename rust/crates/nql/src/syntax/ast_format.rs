//! The AST as indented text, as `python/nql/planner/ast_format.py`, except
//! that a literal is written by `format_literal` (`literal true`, `literal "a"`).

use crate::syntax::ast::*;
use crate::types::value::format_literal;

/// Serialize an AST to an indented tree. Each node shows its kind, any
/// name/value/op it carries, and its source span. Children are indented.
pub fn format_ast(root: &Expression) -> String {
    let mut lines: Vec<String> = Vec::new();
    walk_expression(&mut lines, root, 0);
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn span(node_span: crate::syntax::span::Span) -> String {
    format!("@{}:{}", node_span.start, node_span.end)
}

fn write_binder(lines: &mut Vec<String>, binder: &Option<Binder>, indent: usize) {
    if let Some(binder) = binder {
        lines.push(format!(
            "{}  binder \"{}\" {}",
            " ".repeat(indent),
            binder.name,
            span(binder.span)
        ));
    }
}

fn walk_field(lines: &mut Vec<String>, field: &Field, indent: usize) {
    let prefix = " ".repeat(indent);
    match field {
        Field::Named(named) => {
            lines.push(format!(
                "{prefix}named_field \"{}\" {}",
                named.name,
                span(named.span)
            ));
            walk_expression(lines, &named.expr, indent + 2);
        }
        Field::Star(star) => lines.push(format!("{prefix}star {}", span(star.span))),
    }
}

fn walk_struct(lines: &mut Vec<String>, node: &Struct, indent: usize) {
    lines.push(format!("{}struct {}", " ".repeat(indent), span(node.span)));
    write_binder(lines, &node.binder, indent);
    for field in &node.fields {
        walk_field(lines, field, indent + 2);
    }
}

fn walk_expression(lines: &mut Vec<String>, node: &Expression, indent: usize) {
    let prefix = " ".repeat(indent);
    match node {
        Expression::Literal(n) => lines.push(format!(
            "{prefix}literal {} {}",
            format_literal(&n.value),
            span(n.span)
        )),
        Expression::Struct(n) => walk_struct(lines, n, indent),
        Expression::ListLiteral(n) => {
            lines.push(format!("{prefix}list_literal {}", span(n.span)));
            for element in &n.elements {
                walk_expression(lines, element, indent + 2);
            }
        }
        Expression::Dot(n) => {
            lines.push(format!("{prefix}dot {}", span(n.span)));
            walk_expression(lines, &n.source, indent + 2);
            walk_expression(lines, &n.body, indent + 2);
        }
        Expression::FieldAccess(n) => lines.push(format!(
            "{prefix}field_access \"{}\" {}",
            n.name,
            span(n.span)
        )),
        Expression::StructProjection(n) => {
            lines.push(format!("{prefix}struct_projection {}", span(n.span)));
            walk_struct(lines, &n.struct_, indent + 2);
        }
        Expression::BinaryExpr(n) => {
            lines.push(format!("{prefix}binary_expr {} {}", n.op, span(n.span)));
            walk_expression(lines, &n.left, indent + 2);
            walk_expression(lines, &n.right, indent + 2);
        }
        Expression::UnaryExpr(n) => {
            lines.push(format!("{prefix}unary_expr {} {}", n.op, span(n.span)));
            walk_expression(lines, &n.operand, indent + 2);
        }
        Expression::Coalesce(n) => {
            lines.push(format!("{prefix}coalesce {}", span(n.span)));
            walk_expression(lines, &n.value, indent + 2);
            walk_expression(lines, &n.fallback, indent + 2);
        }
        Expression::AssertPresent(n) => {
            lines.push(format!("{prefix}assert_present {}", span(n.span)));
            walk_expression(lines, &n.operand, indent + 2);
        }
        Expression::Cast(n) => {
            let kind = if n.cast_if { "cast_if" } else { "cast" };
            lines.push(format!("{prefix}{kind} {}", span(n.span)));
            walk_expression(lines, &n.operand, indent + 2);
            walk_expression(lines, &n.target, indent + 2);
        }
        Expression::Bracket(n) => {
            lines.push(format!("{prefix}bracket {}", span(n.span)));
            walk_expression(lines, &n.operand, indent + 2);
            write_binder(lines, &n.binder, indent);
            walk_expression(lines, &n.expr, indent + 2);
        }
        Expression::Slice(n) => {
            lines.push(format!("{prefix}slice {}", span(n.span)));
            walk_expression(lines, &n.operand, indent + 2);
            for (name, bound) in [("from", &n.from), ("to", &n.to)] {
                if let Some(bound) = bound {
                    lines.push(format!("{prefix}  {name}:"));
                    walk_expression(lines, bound, indent + 4);
                }
            }
        }
        Expression::Lambda(n) => {
            lines.push(format!("{prefix}lambda {}", span(n.span)));
            write_binder(lines, &Some(n.binder.clone()), indent);
            walk_expression(lines, &n.body, indent + 2);
        }
        Expression::Call(n) => {
            lines.push(format!("{prefix}call \"{}\" {}", n.name, span(n.span)));
            for arg in &n.args {
                walk_expression(lines, arg, indent + 2);
            }
            for arg in &n.named_args {
                lines.push(format!(
                    "{}named_arg \"{}\" {}",
                    " ".repeat(indent + 2),
                    arg.name,
                    span(arg.span)
                ));
                walk_expression(lines, &arg.expr, indent + 4);
            }
        }
        Expression::NameRef(n) => {
            lines.push(format!("{prefix}name_ref \"{}\" {}", n.name, span(n.span)))
        }
        Expression::Pipe(n) => {
            lines.push(format!("{prefix}pipe {}", span(n.span)));
            write_binder(lines, &n.binder, indent);
            lines.push(format!("{prefix}  input:"));
            walk_expression(lines, &n.input, indent + 4);
            lines.push(format!("{prefix}  body:"));
            walk_expression(lines, &n.body, indent + 4);
        }
        Expression::ValueProjection(n) => {
            lines.push(format!("{prefix}value_projection {}", span(n.span)));
            write_binder(lines, &n.binder, indent);
            walk_expression(lines, &n.expr, indent + 2);
        }
    }
}
