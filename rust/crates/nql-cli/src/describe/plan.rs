//! The `type:` and `plan:` sections, or `annotation error:` / `unsupported:`.

use std::panic::{catch_unwind, AssertUnwindSafe};

use nql::error::ErrorKind;
use nql::plan::builder::Builder;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::syntax::error_format::format_error;

use super::plan_checks::check_plan;
use super::{catalogs, functions, indent, types, Describing, Stage};

pub fn run(describing: &mut Describing) -> Option<Stage> {
    let ast = describing.ast.as_ref().expect("the ast stage ran first");
    let catalog = catalogs()
        .get(describing.catalog_name)
        .unwrap_or_else(|| panic!("no catalog {:?}", describing.catalog_name));
    let source = describing.source;
    // A panic is a bug in the builder: it is shown as a section, so the
    // harness counts the query as differing and goes on.
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        Builder::new(catalog, functions(), types()).build(ast)
    }));
    let built = match outcome {
        Err(panic) => return Some(Stage::End(panic_section(panic.as_ref()))),
        Ok(Err(error)) => {
            let label = match error.kind {
                ErrorKind::Unsupported => "unsupported",
                _ => "annotation error",
            };
            return Some(Stage::End(format!(
                "{label}:\n{}",
                indent(&format_error(&error, source))
            )));
        }
        Ok(Ok(built)) => built,
    };

    // The checks every built plan passes; a failure is reported to the
    // harness, not shown.
    let checked = catch_unwind(AssertUnwindSafe(|| check_plan(source, &built)));
    describing.plan_check = match checked {
        Ok(Ok(())) => None,
        Ok(Err(message)) => Some(message),
        Err(panic) => Some(panic_message(panic.as_ref())),
    };

    // The type with the plan's alignment names, then the plan.
    let mut type_formatter = TypeFormatter::new();
    let plan_text = format_lqp(&built.plan, built.root, &mut type_formatter);
    let type_text = type_formatter.format(built.plan.ty(built.root));
    let section = format!("type: {type_text}\nplan:\n{}", indent(&plan_text));
    describing.built = Some(built);
    Some(Stage::Continue(section))
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = panic.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = panic.downcast_ref::<&str>() {
        (*message).to_string()
    } else {
        "a panic".to_string()
    }
}

fn panic_section(panic: &(dyn std::any::Any + Send)) -> String {
    format!("panic:\n{}", indent(&panic_message(panic)))
}
