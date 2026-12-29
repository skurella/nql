//! The rule that rewrites Python's description before it is compared with
//! Rust's: a literal and a scan's key are written as NQL writes them
//! ([`rewrite_reprs`]).

use nql::syntax::pyrepr::rewrite_reprs;

use crate::description::{Description, Section, Stage};
use crate::python::FamilyDescriptions;

/// Each family with the rule applied to Python's descriptions.
pub fn apply_to(families: Vec<FamilyDescriptions>) -> Vec<FamilyDescriptions> {
    families
        .into_iter()
        .map(|family| FamilyDescriptions {
            descriptions: family.descriptions.iter().map(apply).collect(),
            ..family
        })
        .collect()
}

/// `description` with the rule applied to its `ast:` and `plan:` sections.
fn apply(description: &Description) -> Description {
    let sections = description
        .sections()
        .iter()
        .map(|section| Section {
            header: section.header,
            text: match section.header.stage() {
                Stage::Ast | Stage::Plan => rewrite_reprs(&section.text),
                Stage::Type | Stage::Result => section.text.clone(),
            },
        })
        .collect();
    let query = description.query().to_string();
    Description::new(query, sections, "a rewritten description")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_ast_and_plan_sections_are_rewritten() {
        let python = Description::parse(
            "query: true\nast:\n  literal True @0:4\nresult:\n  literal True",
            "test_x.ambr",
            1,
        );

        let text = apply(&python).to_text();

        let expected = "query: true\nast:\n  literal true @0:4\nresult:\n  literal True";
        assert_eq!(text, expected);
    }
}
