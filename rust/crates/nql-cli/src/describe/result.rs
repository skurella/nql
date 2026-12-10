//! The `result:` / `execution error:` section.

use std::panic::{catch_unwind, AssertUnwindSafe};

use nql::exec::describe_result_checked;

use super::{catalogs, indent, Describing, Stage};

pub fn run(describing: &mut Describing) -> Option<Stage> {
    let built = describing.built.as_ref().expect("the plan stage ran first");
    let catalog = &catalogs()[describing.catalog_name];
    // Run the plan, checking every node's value against its type. A panic
    // (a failed check, or a bug) is shown as a section, so the harness counts
    // the query as differing and goes on.
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        describe_result_checked(&built.plan, built.root, catalog)
    }));
    Some(Stage::End(match outcome {
        Ok((label, text)) => format!("{label}:\n{}", indent(&text)),
        Err(panic) => {
            let message = match panic.downcast_ref::<String>() {
                Some(message) => message.clone(),
                None => match panic.downcast_ref::<&str>() {
                    Some(message) => (*message).to_string(),
                    None => "a panic".to_string(),
                },
            };
            format!("execution panic:\n{}", indent(&message))
        }
    }))
}
