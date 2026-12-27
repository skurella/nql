//! The check of Rust against Python's snapshots.

use std::collections::HashMap;

use nql_conformance::compare::compare_families;
use nql_conformance::description::{Description, Header, Section, Stage};
use nql_conformance::python::read_python;
use nql_conformance::unmatched::{Unmatched, differences, parse_unmatched, to_text};
use nql_conformance::{UPDATE_COMMAND, find_unmatched, read_file, unmatched_path};

#[test]
fn unmatched_json_is_what_update_writes() {
    let path = unmatched_path();
    let file = path.display().to_string();
    let text = read_file(&path);
    let listed = parse_unmatched(&text, &file);

    let found = find_unmatched();

    let current = text == to_text(&found);
    assert!(
        current,
        "{file} is not what `{UPDATE_COMMAND}`, run from `rust/`, writes now.\n{}",
        differences(&listed, &found)
    );
}

#[test]
fn pythons_own_descriptions_differ_nowhere() {
    let families = read_python();
    // One query can be in families on different catalogs.
    let mut python = HashMap::new();
    for family in &families {
        for description in &family.descriptions {
            let query = description.query();
            python.insert((family.catalog.as_str(), query), description);
        }
    }

    let unmatched = compare_families(&families, &Stage::ALL, |query, catalog| {
        python[&(catalog, query)].clone()
    });

    assert_eq!(unmatched, Unmatched::new());
}

/// `description` with one character more in its result.
fn with_longer_result(description: &Description) -> Description {
    let sections = description
        .sections()
        .iter()
        .map(|section| {
            let mut text = section.text.clone();
            if section.header == Header::Result {
                text.push('!');
            }
            Section {
                header: section.header,
                text,
            }
        })
        .collect();
    Description::new(description.query().to_string(), sections, "a changed copy")
}

#[test]
fn one_changed_character_is_found_at_its_query_and_stage() {
    let families = read_python();
    let family = &families[..1];
    let changed = family[0]
        .descriptions
        .iter()
        .find(|description| description.section_of(Stage::Result).is_some())
        .unwrap();
    let changed_query = changed.query();

    let unmatched = compare_families(family, &Stage::ALL, |query, _catalog| {
        let original = family[0]
            .descriptions
            .iter()
            .find(|description| description.query() == query)
            .unwrap();
        if query == changed_query {
            with_longer_result(original)
        } else {
            original.clone()
        }
    });

    let queries = [(changed_query.to_string(), "result".to_string())];
    let expected = Unmatched::from([(family[0].name.clone(), queries.into())]);
    assert_eq!(unmatched, expected);
}
