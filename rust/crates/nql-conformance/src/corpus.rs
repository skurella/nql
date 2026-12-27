//! Reads `rust/corpus/corpus.json`, which `python/tools/export_corpus.py`
//! writes.

use serde::Deserialize;

/// The file, without its `catalogs`, which the harness does not model.
#[derive(Deserialize)]
struct CorpusFile {
    corpus: Vec<Entry>,
}

/// One entry of the corpus.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Entry {
    Family(Family),
    EquivalenceList(EquivalenceList),
}

/// Queries on one catalog. Python has a snapshot of each. An entry with other
/// keys is rejected.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Family {
    pub name: String,
    pub catalog: String,
    pub queries: Vec<String>,
}

/// Pairs of queries that share something. These have no snapshots. An entry
/// with other keys is rejected.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquivalenceList {
    pub name: String,
    pub kind: String,
    pub catalog: String,
    pub pairs: Vec<(String, String)>,
}

/// The entries in `text`, the content of the file named `file`.
pub fn parse_corpus(text: &str, file: &str) -> Vec<Entry> {
    let corpus_file: CorpusFile =
        serde_json::from_str(text).unwrap_or_else(|error| panic!("{file}: {error}"));
    corpus_file.corpus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_and_an_equivalence_list_are_told_apart() {
        let text = r#"{"catalogs": {}, "corpus": [
            {"name": "values", "catalog": "university", "queries": ["1"]},
            {"name": "same", "kind": "same type and result", "catalog": "university",
             "pairs": [["1", "1 + 0"]]}
        ]}"#;

        let entries = parse_corpus(text, "corpus.json");

        assert!(matches!(entries[0], Entry::Family(_)));
        assert!(matches!(entries[1], Entry::EquivalenceList(_)));
    }

    #[test]
    #[should_panic(expected = "corpus.json: ")]
    fn an_entry_with_an_unknown_key_is_rejected() {
        let text = r#"{"corpus": [
            {"name": "values", "catalog": "university", "queries": [], "skip": true}
        ]}"#;

        parse_corpus(text, "corpus.json");
    }
}
