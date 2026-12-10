//! `describe`: the query and what each stage makes of it, up to the first
//! error, as Python's `describe` in `python/tests/planner/snapshot/__init__.py`.
//!
//! Each stage is a function in its own file, called in order. A stage returns
//! `Some(Stage::Continue(section))` to add a section and go on,
//! `Some(Stage::End(section))` to add the last section (an error or the
//! result), or `None` when it is not implemented yet: the description stops.

mod ast;
mod plan;
mod plan_checks;
mod result;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use nql::plan::builder::Built;
use nql::plan::catalog::SchemaCatalog;
use nql::plan::functions::FunctionCatalog;
use nql::stdlib::types::DefaultTypeCatalog;

/// The catalogs of `corpus.json`, by name.
pub fn catalogs() -> &'static BTreeMap<String, SchemaCatalog> {
    static CATALOGS: OnceLock<BTreeMap<String, SchemaCatalog>> = OnceLock::new();
    CATALOGS.get_or_init(|| {
        nql::stdlib::corpus::load_catalogs(include_str!("../../../../corpus/corpus.json"))
    })
}

/// The standard function catalog.
pub fn functions() -> &'static FunctionCatalog {
    static FUNCTIONS: OnceLock<FunctionCatalog> = OnceLock::new();
    FUNCTIONS.get_or_init(nql::stdlib::function_catalog)
}

/// The default type catalog.
pub fn types() -> &'static DefaultTypeCatalog {
    static TYPES: OnceLock<DefaultTypeCatalog> = OnceLock::new();
    TYPES.get_or_init(nql::stdlib::types::type_catalog)
}

/// What a stage makes of the query.
#[allow(dead_code)] // constructed by the stages C1, C4 and C5 fill
pub enum Stage {
    Continue(String),
    End(String),
}

/// What every stage may read. Later chunks add the products of earlier
/// stages here (the AST, the plan).
#[allow(dead_code)] // read by the stages C1, C4 and C5 fill
pub struct Describing<'a> {
    pub source: &'a str,
    pub catalog_name: &'a str,
    pub ast: Option<nql::syntax::ast::Expression>,
    /// The plan the builder made, its root, and the source spans, once the
    /// plan stage has built it.
    pub built: Option<Built>,
    /// Why the checks every built plan must pass failed (`plan_checks`).
    pub plan_check: Option<String>,
}

/// A description, how many stages (of `ast`, `plan`, `result`) are
/// implemented as far as it reached, and whether the plan checks failed.
pub struct Described {
    pub text: String,
    /// A stage that returned `None` is not implemented, and the description
    /// stops there.
    pub not_implemented: Option<usize>,
    pub plan_check: Option<String>,
}

/// The description of `source` on the catalog called `catalog_name`.
pub fn describe(source: &str, catalog_name: &str) -> String {
    describe_stages(source, catalog_name).text
}

/// The description, and what the stages found besides.
pub fn describe_stages(source: &str, catalog_name: &str) -> Described {
    let query = if source.contains('\n') {
        format!("query:\n{}", indent(source))
    } else {
        format!("query: {source}")
    };
    let mut sections = vec![query];
    let mut describing = Describing {
        source,
        catalog_name,
        ast: None,
        built: None,
        plan_check: None,
    };
    let mut not_implemented = None;
    let stages: [fn(&mut Describing) -> Option<Stage>; 3] = [ast::run, plan::run, result::run];
    for (index, stage) in stages.into_iter().enumerate() {
        match stage(&mut describing) {
            Some(Stage::Continue(section)) => sections.push(section),
            Some(Stage::End(section)) => {
                sections.push(section);
                break;
            }
            None => {
                not_implemented = Some(index);
                break;
            }
        }
    }
    Described {
        text: sections.join("\n"),
        not_implemented,
        plan_check: describing.plan_check,
    }
}

/// Python's `textwrap.indent(text.rstrip("\n"), "  ")`: lines are split as
/// `str.splitlines(keepends=True)` does, and a line that is blank or only
/// whitespace (`str.isspace`) is not indented.
pub fn indent(text: &str) -> String {
    let text = text.trim_end_matches('\n');
    let mut out = String::new();
    let mut line_start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let mut end = i + c.len_utf8();
        if c == '\r' {
            if let Some(&(j, '\n')) = chars.peek() {
                chars.next();
                end = j + 1;
            }
        } else if !matches!(
            c,
            '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            continue;
        }
        push_indented(&mut out, &text[line_start..end]);
        line_start = end;
    }
    push_indented(&mut out, &text[line_start..]);
    out
}

fn push_indented(out: &mut String, line: &str) {
    if !line
        .trim_matches(nql::syntax::pychar::py_isspace)
        .is_empty()
    {
        out.push_str("  ");
    }
    out.push_str(line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_query() {
        assert!(describe("1 + 2", "university").starts_with("query: 1 + 2\nast:\n"));
    }

    #[test]
    fn multi_line_query_is_indented() {
        assert!(describe("a\n\n  \nb\n\n", "university")
            .starts_with("query:\n  a\n\n  \n  b\nparse error:\n"));
    }

    #[test]
    fn indent_keeps_blank_lines_empty() {
        assert_eq!(indent("x\n\ny\n"), "  x\n\n  y");
        assert_eq!(indent(""), "");
        assert_eq!(indent("x\r"), "  x\r");
        assert_eq!(indent("x\r$"), "  x\r  $");
        assert_eq!(
            indent("a\r\nb\u{85}c\u{2028}\u{a0}\x0b d\x1ce"),
            "  a\r\n  b\u{85}  c\u{2028}\u{a0}\x0b   d\x1c  e"
        );
    }
}
