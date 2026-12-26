//! What a saved state belongs to: the query, what it reads and how the plan
//! reads it. A state of another is refused, saying what differs.

use super::Prepared;
use crate::maintain::View;
use crate::package::{redact, Request};
use crate::plan::format::{format_lqp, TypeFormatter};
use crate::types::syntax::type_syntax;

/// Facts by name, in the order they are compared.
pub(super) type Identity = Vec<(String, String)>;

/// `options` says what the sources are beyond their types; where it is empty,
/// their readers do.
pub(super) fn identity(prepared: &Prepared, view: &View, options: &[(String, String)]) -> Identity {
    let mut facts = vec![("query".to_string(), prepared.query.clone())];
    for source in view.sources() {
        let name = source.name;
        facts.push((
            format!("type of the source '{name}'"),
            type_syntax(source.ty),
        ));
        if let Some(feed) = source.reader.feed() {
            facts.push((
                format!("rows of the source '{name}'"),
                format!("{:?}, only added: {}", feed.names, feed.grows),
            ));
        }
        if options.is_empty() {
            let described = source.reader.describe(&Request::default());
            facts.push((format!("source '{name}'"), redact(&described)));
        }
    }
    facts.extend(
        options
            .iter()
            .map(|(name, value)| (name.clone(), redact(value))),
    );
    let (plan, root) = &prepared.as_built;
    let plan = format_lqp(plan, *root, &mut TypeFormatter::new());
    facts.push(("plan".to_string(), plan));
    facts
}

/// The first fact that differs, said; None where the two are the same.
pub(super) fn difference(saved: &[(String, String)], now: &[(String, String)]) -> Option<String> {
    let of = |facts: &[(String, String)], name: &str| {
        let found = facts.iter().find(|(n, _)| n == name);
        found.map(|(_, value)| value.clone())
    };
    for (name, value) in now {
        match of(saved, name) {
            None => return Some(format!("the {name} was not there")),
            Some(before) if before == *value => {}
            Some(before) if name == "plan" => {
                let changed = |(a, b): &(&str, &str)| a != b;
                let line = before.lines().zip(value.lines()).find(changed);
                return Some(match line {
                    Some((a, b)) => format!("the plan differs: `{a}` is now `{b}`"),
                    None => "the plan differs".to_string(),
                });
            }
            Some(before) => return Some(format!("the {name} was `{before}` and is `{value}`")),
        }
    }
    let gone = saved.iter().find(|(name, _)| of(now, name).is_none());
    gone.map(|(name, _)| format!("the {name} is gone"))
}
