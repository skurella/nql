//! A type in the language's type notation (`types/syntax.py`).

use super::element::Kind;
use super::ty::NqlType;

/// `ty` in the language's type notation, without alignments: `int`, `int?`,
/// `list(int?)?`, `struct{f: int, g: list(text)}`.
pub fn type_syntax(ty: &NqlType) -> String {
    let mut written = match &ty.kind {
        Kind::Primitive(p) => p.qualified_name().to_string(),
        Kind::List(list) => format!("list({})", type_syntax(&list.item)),
        Kind::Struct(s) => {
            let entries: Vec<String> = s
                .fields
                .iter()
                .map(|f| format!("{}: {}", f.name, type_syntax(&f.ty)))
                .collect();
            format!("struct{{{}}}", entries.join(", "))
        }
    };
    if ty.optional {
        written.push('?');
    }
    written
}
