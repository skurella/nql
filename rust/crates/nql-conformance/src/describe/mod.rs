//! Rust's description of a query, as Python's `describe`
//! (`python/tests/planner/snapshot/__init__.py`) writes it. Each stage is in
//! its own file.

mod ast;
mod plan;
mod result;

pub(crate) use plan::catalogs;

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

use nql::syntax::ast::Expression;

use crate::description::{Description, Header, Section, Stage};

/// The stages Rust has built.
pub const BUILT: &[Stage] = &[Stage::Ast, Stage::Type, Stage::Plan, Stage::Result];

/// The stack a description needs: parsing, formatting and dropping an AST
/// recurse.
const STACK: usize = 64 << 20;

/// What a stage may read: the query, the catalog's name and what earlier
/// stages made of the query.
struct Describing<'a> {
    source: &'a str,
    catalog: &'a str,
    /// The AST, once the `ast` stage has parsed one.
    ast: Option<Expression>,
    /// The plan and its catalog, once the `plan` stage has built one.
    planned: Option<plan::Planned>,
}

/// What a stage makes of the query.
enum Step {
    /// Its sections; the next stage runs.
    Continue(Vec<Section>),
    /// Its sections, the last of them an error or the result.
    End(Vec<Section>),
}

/// A section with `text` less its final line breaks, as Python's `describe`
/// writes it.
fn section(header: Header, text: &str) -> Section {
    Section {
        header,
        text: text.trim_end_matches('\n').to_string(),
    }
}

/// A stage, with a header of its stage, for the section of its panic.
type Run = (Header, fn(&mut Describing) -> Step);

const STAGES: [Run; 3] = [
    (Header::Ast, ast::run),
    (Header::Plan, plan::run),
    (Header::Result, result::run),
];

/// What the built stages make of `query` on the catalog named `catalog`. A
/// stage that panics gives a `panic` section saying so.
pub fn describe(query: &str, catalog: &str) -> Description {
    run_stages(query, catalog, &STAGES)
}

fn run_stages(query: &str, catalog: &str, stages: &[Run]) -> Description {
    let mut describing = Describing {
        source: query,
        catalog,
        ast: None,
        planned: None,
    };
    let mut sections = Vec::new();
    for &(header, stage) in stages {
        match catch_unwind(AssertUnwindSafe(|| stage(&mut describing))) {
            Ok(Step::Continue(added)) => sections.extend(added),
            Ok(Step::End(added)) => {
                sections.extend(added);
                break;
            }
            Err(payload) => {
                let text = format!("panicked: {}", panic_message(payload.as_ref()));
                let header = Header::Panic(header.stage());
                sections.push(Section { header, text });
                break;
            }
        }
    }
    Description::new(query.to_string(), sections, "Rust's description")
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return message;
    }
    match payload.downcast_ref::<String>() {
        Some(message) => message,
        None => "with no message",
    }
}

/// Run `work` on a thread with a stack large enough to describe queries.
pub fn with_big_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, work)
            .expect("a thread starts")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panics(_: &mut Describing) -> Step {
        panic!("no {}", "stage")
    }

    #[test]
    fn a_query_that_runs_has_its_ast_type_plan_and_result() {
        let description = describe("1", "university");

        assert_eq!(
            description.to_text(),
            "query: 1\nast:\n  literal 1 @0:1\ntype: int\nplan:\n  %0 = literal 1 : int\nresult:\n  1"
        );
    }

    #[test]
    fn a_query_that_does_not_build_has_its_error() {
        let description = describe("a", "university");

        assert_eq!(
            description.to_text(),
            "query: a\nast:\n  name_ref \"a\" @0:1\nannotation error:\n  \
             name 'a' not in scope\n\n  1 | a\n    | ^"
        );
    }

    #[test]
    fn a_query_that_does_not_parse_has_its_error() {
        let description = describe("a\n$", "university");

        let expected = "query:\n  a\n  $\nparse error:\n  \
                        unexpected character '$' at line 2, column 1\n\n  \
                        1 | a\n  2 | $\n    | ^";
        assert_eq!(description.to_text(), expected);
    }

    #[test]
    fn a_stage_that_panics_has_a_section_saying_so() {
        let description = with_big_stack(|| {
            run_stages(
                "a",
                "university",
                &[(Header::Ast, ast::run), (Header::Plan, panics)],
            )
        });

        let section = description.section_of(Stage::Plan).unwrap();
        assert_eq!(section.header.name(), "panic");
        assert_eq!(section.text, "panicked: no stage");
        assert!(description.section_of(Stage::Ast).is_some());
    }
}
