//! The `ast:` / `parse error:` section.

use nql::syntax::ast_format::format_ast;
use nql::syntax::error_format::format_error;
use nql::syntax::parser::parse;

use super::{Describing, Step};
use crate::description::{Header, Section};

pub(super) fn run(describing: &mut Describing) -> Step {
    match parse(describing.source) {
        Ok(ast) => {
            let section = section(Header::Ast, &format_ast(&ast));
            describing.ast = Some(ast);
            Step::Continue(vec![section])
        }
        Err(error) => {
            let text = format_error(&error, describing.source);
            Step::End(vec![section(Header::ParseError, &text)])
        }
    }
}

/// A section with `text` less its final line breaks, as Python's `describe`
/// writes it.
fn section(header: Header, text: &str) -> Section {
    Section {
        header,
        text: text.trim_end_matches('\n').to_string(),
    }
}
