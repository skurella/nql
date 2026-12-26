//! What a saved state belongs to: the query, what it reads and how the plan
//! reads it. A state of another is refused, saying what differs.

use super::Prepared;
use crate::change::bytes::encode;
use crate::error::ExecutionError;
use crate::maintain::View;
use crate::package::{redact, Request};
use crate::types::syntax::type_syntax;

/// Facts by name, in the order they are compared.
pub(super) type Identity = Vec<(String, String)>;

/// `options` says what the sources are beyond their types; where it is empty,
/// their readers do.
pub(super) fn identity(
    prepared: &Prepared,
    view: &View,
    options: &[(String, String)],
) -> Result<Identity, ExecutionError> {
    let mut facts = vec![("query".to_string(), prepared.query.clone())];
    facts.push(("type of the result".to_string(), type_syntax(prepared.ty())));
    for source in view.sources() {
        let name = source.name;
        facts.push((
            format!("type of the source '{name}'"),
            type_syntax(source.ty),
        ));
        if let Some(feed) = source.feed {
            facts.push((
                format!("rows of the source '{name}'"),
                format!("{:?}, only added: {}", feed.names, feed.grows),
            ));
        } else {
            // It is not read again after a restart, so the state is of what it
            // holds.
            let held = view.read_source(source.id)?;
            facts.push((
                format!("contents of the source '{name}'"),
                format!("{:016x}", hash(&encode(|w| w.held(&held)))),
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
    facts.push(("plan".to_string(), view.plan_text()));
    Ok(facts)
}

/// FNV-1a: a hash that is the same in every build.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The first fact that differs, said; None where the two are the same. The
/// query's text is not one: the plan says what a query is, and the text only
/// says why the plan differs.
pub(super) fn difference(saved: &[(String, String)], now: &[(String, String)]) -> Option<String> {
    let of = |facts: &[(String, String)], name: &str| {
        let found = facts.iter().find(|(n, _)| n == name);
        found.map(|(_, value)| value.clone())
    };
    let query = |facts| of(facts, "query").unwrap_or_default();
    let (before, after) = (query(saved), query(now));
    let differs = |said: String| match before == after {
        true => said,
        false => format!("the query was `{before}` and is `{after}`"),
    };
    for (name, value) in now.iter().filter(|(name, _)| name != "query") {
        match of(saved, name) {
            None => return Some(differs(format!("the {name} was not there"))),
            Some(before) if before == *value => {}
            Some(before) if name == "plan" => {
                let changed = |(a, b): &(&str, &str)| a != b;
                let line = before.lines().zip(value.lines()).find(changed);
                return Some(differs(match line {
                    Some((a, b)) => format!("the plan differs: `{a}` is now `{b}`"),
                    None => "the plan differs".to_string(),
                }));
            }
            Some(before) => {
                return Some(differs(format!(
                    "the {name} was `{before}` and is `{value}`"
                )))
            }
        }
    }
    let gone = saved.iter().find(|(name, _)| of(now, name).is_none());
    gone.map(|(name, _)| differs(format!("the {name} is gone")))
}
