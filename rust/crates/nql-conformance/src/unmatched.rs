//! `unmatched.json`, the list of queries and stages where Rust differs from
//! Python: family, then query, then the stages that differ.

use std::collections::BTreeMap;

use crate::UPDATE_COMMAND;

/// For each family and query, the names of the stages that differ, separated by
/// spaces. Both maps are sorted.
pub type Unmatched = BTreeMap<String, BTreeMap<String, String>>;

/// The list as the file holds it: one line per query.
pub fn to_text(unmatched: &Unmatched) -> String {
    let json = serde_json::to_string_pretty(unmatched).expect("a map of strings is valid JSON");
    format!("{json}\n")
}

/// The list in `text`, the content of the file named `file`.
pub fn parse_unmatched(text: &str, file: &str) -> Unmatched {
    serde_json::from_str(text).unwrap_or_else(|error| {
        panic!("{file}: {error}\n`{UPDATE_COMMAND}`, run from `rust/`, rewrites it")
    })
}

/// How many queries of each kind `differences` names.
const SHOWN: usize = 10;

/// How `listed` differs from `found`, the list the comparison gives: for each
/// kind of difference, the number of queries and the first of them. With no
/// such difference, says that only the file's formatting differs.
pub fn differences(listed: &Unmatched, found: &Unmatched) -> String {
    let mut not_listed = Vec::new();
    let mut now_matching = Vec::new();
    let mut other_stages = Vec::new();

    // What was found, against the list.
    for (family, queries) in found {
        for (query, stages) in queries {
            match stages_of(listed, family, query) {
                None => not_listed.push(format!("{family}: {query:?} ({stages})")),
                Some(listed_stages) if listed_stages != stages => other_stages.push(format!(
                    "{family}: {query:?} (listed: {listed_stages}; differs: {stages})"
                )),
                Some(_) => {}
            }
        }
    }
    // What is listed but was not found.
    for (family, queries) in listed {
        for query in queries.keys() {
            if stages_of(found, family, query).is_none() {
                now_matching.push(format!("{family}: {query:?}"));
            }
        }
    }

    let kinds = [
        ("differ but are not listed", not_listed),
        ("are listed but do not differ", now_matching),
        ("are listed with other stages", other_stages),
    ];
    let mut report = String::new();
    for (what, queries) in kinds {
        if queries.is_empty() {
            continue;
        }
        report.push_str(&format!("queries that {what}: {}\n", queries.len()));
        for query in queries.iter().take(SHOWN) {
            report.push_str(&format!("  {query}\n"));
        }
        if queries.len() > SHOWN {
            report.push_str(&format!("  ... and {} more\n", queries.len() - SHOWN));
        }
    }
    if report.is_empty() {
        return "only its formatting differs\n".to_string();
    }
    report
}

fn stages_of<'a>(unmatched: &'a Unmatched, family: &str, query: &str) -> Option<&'a String> {
    unmatched.get(family)?.get(query)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: &[(&str, &str)]) -> Unmatched {
        let queries = entries
            .iter()
            .map(|&(query, stages)| (query.to_string(), stages.to_string()))
            .collect();
        Unmatched::from([("values".to_string(), queries)])
    }

    #[test]
    fn each_kind_of_difference_is_reported() {
        let listed = list(&[("b", "plan"), ("c", "plan")]);
        let found = list(&[("a", "ast"), ("b", "plan result")]);

        let report = differences(&listed, &found);

        let expected = "queries that differ but are not listed: 1\n  \
                        values: \"a\" (ast)\n\
                        queries that are listed but do not differ: 1\n  \
                        values: \"c\"\n\
                        queries that are listed with other stages: 1\n  \
                        values: \"b\" (listed: plan; differs: plan result)\n";
        assert_eq!(report, expected);
    }

    #[test]
    fn equal_lists_differ_in_formatting_only() {
        let listed = list(&[("a", "ast")]);

        assert_eq!(
            differences(&listed, &listed),
            "only its formatting differs\n"
        );
    }

    #[test]
    fn a_long_report_counts_the_queries_it_leaves_out() {
        let queries: Vec<String> = (0..SHOWN + 3).map(|number| number.to_string()).collect();
        let entries: Vec<(&str, &str)> = queries.iter().map(|q| (q.as_str(), "ast")).collect();

        let report = differences(&Unmatched::new(), &list(&entries));

        assert!(report.ends_with("  ... and 3 more\n"));
    }

    #[test]
    fn the_written_list_reads_back_with_one_line_per_query() {
        let unmatched = list(&[("{x: 1}", "plan"), ("a\nb", "ast result")]);

        let text = to_text(&unmatched);

        let expected = "{\n  \"values\": {\n    \
                        \"a\\nb\": \"ast result\",\n    \
                        \"{x: 1}\": \"plan\"\n  }\n}\n";
        assert_eq!(text, expected);
        assert_eq!(parse_unmatched(&text, "unmatched.json"), unmatched);
    }
}
