//! Python's descriptions of the corpus: reads the snapshot files and pairs
//! their snapshots with the queries of `corpus.json`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::corpus::{Entry, Family, parse_corpus};
use crate::description::Description;
use crate::snapshot::{Snapshot, parse_snapshots};
use crate::{read_file, repository_root};

/// A family of the corpus, with Python's description of each of its queries.
pub struct FamilyDescriptions {
    pub name: String,
    pub catalog: String,
    pub descriptions: Vec<Description>,
}

/// Every family of the corpus with Python's descriptions. Panics unless the
/// families and their queries match the snapshot files and their snapshots.
pub fn read_python() -> Vec<FamilyDescriptions> {
    let repository = repository_root();
    let corpus_path = repository.join("rust/corpus/corpus.json");
    let snapshot_directory = repository.join("python/tests/planner/snapshot/__snapshots__");

    let entries = parse_corpus(&read_file(&corpus_path), &corpus_path.display().to_string());
    let families: Vec<Family> = entries
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Family(family) => Some(family),
            Entry::EquivalenceList(_) => None,
        })
        .collect();

    let names: Vec<&str> = families.iter().map(|family| family.name.as_str()).collect();
    check_snapshot_files(&names, &snapshot_directory);

    families
        .into_iter()
        .map(|family| {
            let path = snapshot_directory.join(snapshot_file_name(&family.name));
            let file = path.display().to_string();
            let snapshots = parse_snapshots(&read_file(&path), &file);
            FamilyDescriptions {
                descriptions: match_up(&family.queries, &snapshots, &file),
                name: family.name,
                catalog: family.catalog,
            }
        })
        .collect()
}

fn snapshot_file_name(family: &str) -> String {
    format!("test_{family}.ambr")
}

/// Panics unless each family has its snapshot file and each `.ambr` file in
/// `directory` belongs to a family.
fn check_snapshot_files(families: &[&str], directory: &Path) {
    let expected: BTreeSet<String> = families
        .iter()
        .map(|family| snapshot_file_name(family))
        .collect();
    let at = directory.display();
    let found: BTreeSet<String> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{at}: {error}"))
        .map(|entry| entry.unwrap_or_else(|error| panic!("{at}: {error}")))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".ambr"))
        .collect();

    let missing: Vec<&String> = expected.difference(&found).collect();
    let extra: Vec<&String> = found.difference(&expected).collect();
    let all_match = expected == found;
    assert!(
        all_match,
        "{at}: the snapshot files are not those of the families in corpus.json\n\
         files a family lacks: {missing:?}\n\
         files of no family: {extra:?}"
    );
}

/// The description in each snapshot, found by its query. Panics unless the
/// snapshots' queries are `queries`, each as many times.
fn match_up(queries: &[String], snapshots: &[Snapshot], file: &str) -> Vec<Description> {
    let mut without_snapshot: Vec<&str> = queries.iter().map(String::as_str).collect();
    let mut without_query = Vec::new();
    let mut descriptions = Vec::new();
    for snapshot in snapshots {
        let description = Description::parse(&snapshot.text, file, snapshot.first_line);
        let query = description.query();
        match without_snapshot.iter().position(|&other| other == query) {
            Some(position) => {
                without_snapshot.swap_remove(position);
            }
            None => without_query.push(format!("line {}: {query:?}", snapshot.first_line)),
        }
        descriptions.push(description);
    }

    let all_matched = without_snapshot.is_empty() && without_query.is_empty();
    assert!(
        all_matched,
        "{file}: the snapshots are not those of the family's queries in corpus.json\n\
         queries without a snapshot: {without_snapshot:?}\n\
         snapshots without a query: {without_query:#?}"
    );
    descriptions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "queries without a snapshot: [\"a\"]")]
    fn a_query_in_the_family_twice_needs_two_snapshots() {
        let queries = ["a".to_string(), "a".to_string()];
        let snapshots = [Snapshot {
            first_line: 4,
            text: "query: a".to_string(),
        }];

        match_up(&queries, &snapshots, "test_x.ambr");
    }
}
