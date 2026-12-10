//! `describe`: the query and what each stage makes of it, up to the first
//! error, as Python's `describe` in `python/tests/planner/snapshot/__init__.py`.
//!
//! Each stage is a function in its own file, called in order. A stage returns
//! `Some(Stage::Continue(section))` to add a section and go on,
//! `Some(Stage::End(section))` to add the last section (an error or the
//! result), or `None` when it is not implemented yet: the description stops.

mod ast;
mod plan;
mod result;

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
}

/// The description of `source` on the catalog called `catalog_name`.
pub fn describe(source: &str, catalog_name: &str) -> String {
    describe_stages(source, catalog_name).0
}

/// The description, and how many stages (of `ast`, `plan`, `result`) are
/// implemented as far as the description reached: a stage that returned
/// `None` is not implemented, and the description stops there.
pub fn describe_stages(source: &str, catalog_name: &str) -> (String, Option<usize>) {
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
    (sections.join("\n"), not_implemented)
}

/// Python's `textwrap.indent(text.rstrip("\n"), "  ")`: a line that is blank
/// or only whitespace is not indented.
pub fn indent(text: &str) -> String {
    let text = text.trim_end_matches('\n');
    text.split_inclusive('\n')
        .map(|line| {
            if line
                .trim_matches(nql::syntax::pychar::py_isspace)
                .is_empty()
            {
                line.to_string()
            } else {
                format!("  {line}")
            }
        })
        .collect()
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
    }
}
