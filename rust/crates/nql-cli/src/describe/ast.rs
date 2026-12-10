//! The `ast:` / `parse error:` section.

use nql::syntax::ast_format::format_ast;
use nql::syntax::error_format::format_error;
use nql::syntax::parser::parse;

use super::{indent, Describing, Stage};

pub fn run(describing: &mut Describing) -> Option<Stage> {
    match parse(describing.source) {
        Ok(ast) => {
            let section = format!("ast:\n{}", indent(&format_ast(&ast)));
            describing.ast = Some(ast);
            Some(Stage::Continue(section))
        }
        Err(error) => Some(Stage::End(format!(
            "parse error:\n{}",
            indent(&format_error(&error, describing.source))
        ))),
    }
}
