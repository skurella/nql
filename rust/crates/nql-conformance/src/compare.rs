//! Compares Rust's descriptions with Python's.

use crate::description::{Description, Header, Stage};
use crate::python::FamilyDescriptions;
use crate::unmatched::Unmatched;

/// The stages of `built` whose section differs between the two descriptions:
/// in its header or its text, or because only one of them has it.
pub fn differing_stages(python: &Description, rust: &Description, built: &[Stage]) -> Vec<Stage> {
    Stage::ALL
        .into_iter()
        .filter(|stage| built.contains(stage))
        .filter(|&stage| python.section_of(stage) != rust.section_of(stage))
        .collect()
}

/// The queries and stages where `describe(query, catalog)` differs from
/// Python's description, for the stages of `built`. Panics if a description of
/// Rust's is of another query or has a section of a stage not in `built`, and,
/// naming the queries, if Rust panicked on any: a panic is never listed as a
/// difference.
pub fn compare_families(
    families: &[FamilyDescriptions],
    built: &[Stage],
    describe: impl Fn(&str, &str) -> Description,
) -> Unmatched {
    let mut unmatched = Unmatched::new();
    let mut panicked = Vec::new();
    for family in families {
        for python in &family.descriptions {
            let query = python.query();
            let rust = describe(query, &family.catalog);
            check_rust_description(&rust, query, built);
            // Collected, so that one run names every query that panics.
            for section in rust.sections() {
                if let Header::Panic(stage) = section.header {
                    panicked.push(format!("{}: {query:?} ({})", family.name, stage.name()));
                }
            }
            let stages = differing_stages(python, &rust, built);
            if stages.is_empty() {
                continue;
            }
            let names: Vec<&str> = stages.into_iter().map(Stage::name).collect();
            unmatched
                .entry(family.name.clone())
                .or_default()
                .insert(query.to_string(), names.join(" "));
        }
    }
    assert!(
        panicked.is_empty(),
        "Rust panicked on {} queries:\n  {}",
        panicked.len(),
        panicked.join("\n  ")
    );
    unmatched
}

fn check_rust_description(rust: &Description, query: &str, built: &[Stage]) {
    let described = rust.query();
    assert!(
        described == query,
        "Rust's description of {query:?} is of {described:?}"
    );
    for section in rust.sections() {
        let header = section.header.name();
        assert!(
            built.contains(&section.header.stage()),
            "Rust's description of {query:?} has a {header:?} section, of a stage that is not built"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::description::Section;

    fn description(text: &str) -> Description {
        Description::parse(text, "test_x.ambr", 1)
    }

    fn differing(python: &str, rust: &str) -> Vec<Stage> {
        differing_stages(&description(python), &description(rust), &Stage::ALL)
    }

    #[test]
    fn equal_descriptions_differ_in_no_stage() {
        let text = "query: a\nast:\n  a\ntype: int";

        assert_eq!(differing(text, text), []);
    }

    #[test]
    fn every_stage_with_other_text_differs() {
        let python = "query: a\nast:\n  a\ntype: int\nplan:\n  %0\nresult:\n  1";
        let rust = "query: a\nast:\n  a\ntype: int\nplan:\n  %1\nresult:\n  2";

        assert_eq!(differing(python, rust), [Stage::Plan, Stage::Result]);
    }

    #[test]
    fn the_same_text_under_another_header_differs() {
        let python = "query: a\nannotation error:\n  no";
        let rust = "query: a\nunsupported:\n  no";

        assert_eq!(differing(python, rust), [Stage::Plan]);
    }

    #[test]
    fn a_section_on_one_side_only_differs() {
        let python = "query: a\ntype: int";
        let rust = "query: a";

        assert_eq!(differing(python, rust), [Stage::Type]);
    }

    #[test]
    fn a_stage_that_is_not_built_is_not_compared() {
        let python = description("query: a\ntype: int");
        let rust = description("query: a");

        assert_eq!(differing_stages(&python, &rust, &[Stage::Ast]), []);
    }

    #[test]
    #[should_panic(
        expected = "Rust panicked on 2 queries:\n  values: \"a\" (ast)\n  values: \"b\""
    )]
    fn a_query_that_panics_fails_the_comparison_and_is_named() {
        let families = [FamilyDescriptions {
            name: "values".to_string(),
            catalog: "university".to_string(),
            descriptions: vec![description("query: a"), description("query: b")],
        }];

        compare_families(&families, &[Stage::Ast], |query, _| {
            let section = Section {
                header: Header::Panic(Stage::Ast),
                text: "panicked: no".to_string(),
            };
            Description::new(query.to_string(), vec![section], "a test")
        });
    }

    #[test]
    #[should_panic(expected = "has a \"type\" section, of a stage that is not built")]
    fn a_rust_section_of_a_stage_that_is_not_built_is_rejected() {
        let families = [FamilyDescriptions {
            name: "values".to_string(),
            catalog: "university".to_string(),
            descriptions: vec![description("query: a")],
        }];

        compare_families(&families, &[Stage::Ast], |_, _| {
            description("query: a\ntype: int")
        });
    }
}
