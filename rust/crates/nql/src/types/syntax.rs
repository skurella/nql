//! A type in the language's type notation (`types/syntax.py`).

use crate::syntax::names::quoted;

use super::element::Kind;
use super::ty::NqlType;

/// `ty` in the language's type notation, without alignments: `int`, `int?`,
/// `list(int?)?`, `struct{f: int, g: list(text)}`.
pub fn type_syntax(ty: &NqlType) -> String {
    written(ty, ('{', '}'))
}

/// As `type_syntax`, with a struct type as a query writes it:
/// `struct(f: int, g: list(text))`.
pub fn cast_target_syntax(ty: &NqlType) -> String {
    written(ty, ('(', ')'))
}

fn written(ty: &NqlType, brackets: (char, char)) -> String {
    let mut text = match &ty.kind {
        Kind::Primitive(p) => p.qualified_name().to_string(),
        Kind::List(list) => format!("list({})", written(&list.item, brackets)),
        Kind::Struct(s) => {
            let entries: Vec<String> = s
                .fields
                .iter()
                .map(|f| format!("{}: {}", quoted(&f.name), written(&f.ty, brackets)))
                .collect();
            format!("struct{}{}{}", brackets.0, entries.join(", "), brackets.1)
        }
    };
    if ty.optional {
        text.push('?');
    }
    text
}
