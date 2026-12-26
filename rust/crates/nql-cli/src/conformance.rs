//! `nql conformance`: Rust's description of every corpus query against the
//! description in Python's syrupy snapshots, stage by stage.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Deserialize;

use crate::describe::{describe_stages, indent, Described};
use crate::rules::{apply_rules, split_sections, Section};

#[derive(Deserialize)]
struct Corpus {
    families: Vec<Family>,
}

#[derive(Deserialize)]
struct Family {
    test: String,
    catalog: String,
    queries: Vec<String>,
}

/// A stage and the sections that belong to it.
struct StageSpec {
    name: &'static str,
    sections: &'static [&'static str],
    /// Index into the stages of `describe`; `None` stops the description.
    describe_stage: usize,
}

const STAGES: [StageSpec; 4] = [
    StageSpec {
        name: "ast",
        sections: &["ast", "parse error"],
        describe_stage: 0,
    },
    StageSpec {
        name: "type",
        sections: &["type"],
        describe_stage: 1,
    },
    StageSpec {
        name: "plan",
        sections: &["plan", "annotation error", "unsupported", "panic"],
        describe_stage: 1,
    },
    StageSpec {
        name: "result",
        sections: &["result", "execution error", "execution panic"],
        describe_stage: 2,
    },
];

#[derive(Default)]
struct Counts {
    matched: usize,
    differing: usize,
    not_yet: usize,
    not_applicable: usize,
    differences: String,
}

pub fn rust_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the rust directory exists")
}

/// The entries of a syrupy file: each body with the snapshot's two-space
/// indent removed.
fn read_snapshots(path: &Path) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut bodies = Vec::new();
    let mut lines = text.split('\n');
    while let Some(line) = lines.next() {
        if !line.starts_with("# name: ") {
            continue;
        }
        let opening = lines.next();
        assert_eq!(opening, Some("  '''"), "{line}");
        let mut body = Vec::new();
        for line in lines.by_ref() {
            if line == "  '''" {
                break;
            }
            body.push(line.strip_prefix("  ").unwrap_or(line).to_string());
        }
        bodies.push(body);
    }
    bodies
}

fn query_section(source: &str) -> String {
    if source.contains('\n') {
        format!("query:\n{}", indent(source))
    } else {
        format!("query: {source}")
    }
}

fn section_of<'a>(sections: &'a [Section], names: &[&str]) -> Option<&'a Section> {
    sections.iter().find(|s| names.contains(&s.name.as_str()))
}

pub fn run(args: &[String]) -> ExitCode {
    let mut wanted: Vec<String> = STAGES.iter().map(|s| s.name.to_string()).collect();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--stages" {
            match rest.next() {
                Some(list) => wanted = list.split(',').map(str::to_string).collect(),
                None => {
                    eprintln!("--stages needs a list");
                    return ExitCode::FAILURE;
                }
            }
        } else {
            eprintln!("usage: nql conformance [--stages ast,type,plan,result]");
            return ExitCode::FAILURE;
        }
    }
    for name in &wanted {
        if !STAGES.iter().any(|s| s.name == name) {
            eprintln!("unknown stage {name}");
            return ExitCode::FAILURE;
        }
    }
    // A panic is reported as a difference, not printed.
    std::panic::set_hook(Box::new(|_| {}));
    // Describe on a thread with a large stack.
    let handle = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || conformance(&wanted))
        .expect("spawn");
    match handle.join() {
        Ok(code) => code,
        Err(_) => ExitCode::FAILURE,
    }
}

fn conformance(wanted: &[String]) -> ExitCode {
    let root = rust_dir();
    let corpus: Corpus = serde_json::from_str(
        &std::fs::read_to_string(root.join("corpus/corpus.json")).expect("corpus.json"),
    )
    .expect("corpus.json parses");
    let snapshot_dir = root.join("../python/tests/planner/snapshot/__snapshots__");

    // The stages `describe` implements: those before the first that stops it.
    let first_missing = describe_stages("1", "university")
        .not_implemented
        .unwrap_or(usize::MAX);

    let mut counts: Vec<Counts> = STAGES.iter().map(|_| Counts::default()).collect();
    let mut missing = 0usize;
    let mut unused = 0usize;
    // Snapshot files and entries the corpus cannot account for.
    let mut malformed = 0usize;
    let mut total = 0usize;
    // Every .ambr file belongs to a corpus family.
    let tests: HashSet<String> = corpus.families.iter().map(|f| f.test.clone()).collect();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&snapshot_dir)
        .unwrap_or_else(|e| panic!("{}: {e}", snapshot_dir.display()))
        .map(|entry| entry.expect("read the snapshot directory").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ambr"))
        .collect();
    files.sort();
    for file in &files {
        let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if !tests.contains(stem) {
            malformed += 1;
            eprintln!("snapshot file without a corpus family: {}", file.display());
        }
    }
    for family in &corpus.families {
        let bodies = read_snapshots(&snapshot_dir.join(format!("{}.ambr", family.test)));
        let mut by_query: HashMap<String, Vec<String>> = HashMap::new();
        for body in bodies {
            let sections = split_sections(&body.join("\n"));
            let Some(query) = sections.first().filter(|s| s.name == "query") else {
                malformed += 1;
                eprintln!(
                    "snapshot entry in {} whose first section is not `query:`: {:?}",
                    family.test,
                    body.first()
                );
                continue;
            };
            // A family may list a query twice, which pytest numbers: the
            // entries must then say the same.
            if by_query
                .get(&query.text)
                .is_some_and(|other| other != &body)
            {
                malformed += 1;
                eprintln!(
                    "duplicate snapshot entry in {}: {:?}",
                    family.test, query.text
                );
                continue;
            }
            by_query.insert(query.text.clone(), body);
        }
        let wanted_entries: HashSet<String> =
            family.queries.iter().map(|q| query_section(q)).collect();
        for entry in by_query.keys() {
            if !wanted_entries.contains(entry) {
                unused += 1;
                eprintln!(
                    "snapshot entry without a corpus query in {}: {entry:?}",
                    family.test
                );
            }
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for source in &family.queries {
            if !seen.insert(source) {
                continue;
            }
            total += 1;
            let Some(body) = by_query.get(&query_section(source)) else {
                missing += 1;
                eprintln!("no snapshot for {:?} in {}", source, family.test);
                continue;
            };
            let python = apply_rules(split_sections(&body.join("\n")), source);
            let catalog = family.catalog.clone();
            let query = source.clone();
            let described = std::panic::catch_unwind(move || describe_stages(&query, &catalog))
                .unwrap_or_else(|_| Described {
                    text: format!("query: {source}\npanic:"),
                    not_implemented: None,
                    plan_check: None,
                });
            let rust = split_sections(&described.text);
            for (spec, count) in STAGES.iter().zip(counts.iter_mut()) {
                if !wanted.iter().any(|w| w == spec.name) {
                    continue;
                }
                if spec.describe_stage >= first_missing {
                    count.not_yet += 1;
                    continue;
                }
                let py = section_of(&python, spec.sections);
                let rs = section_of(&rust, spec.sections);
                // A plan that fails its checks counts as differing.
                if let (Some(message), "plan") = (&described.plan_check, spec.name) {
                    count.differing += 1;
                    let _ = write!(
                        count.differences,
                        "== {} (family {}, catalog {})\n-- plan check failed:\n{message}\n\n",
                        query_section(source),
                        family.test,
                        family.catalog,
                    );
                    continue;
                }
                match (py, rs) {
                    (None, None) => count.not_applicable += 1,
                    (Some(p), Some(r)) if p.text == r.text => count.matched += 1,
                    (p, r) => {
                        count.differing += 1;
                        let _ = write!(
                            count.differences,
                            "== {} (family {}, catalog {})\n-- python:\n{}\n-- rust:\n{}\n\n",
                            query_section(source),
                            family.test,
                            family.catalog,
                            p.map_or("(none)", |s| &s.text),
                            r.map_or("(none)", |s| &s.text),
                        );
                    }
                }
            }
        }
    }

    let out_dir = root.join("target/conformance");
    std::fs::create_dir_all(&out_dir).expect("create the conformance directory");
    println!("{total} corpus queries");
    if missing > 0 {
        println!("{missing} without a snapshot");
    }
    if unused > 0 {
        println!("{unused} snapshot entries without a corpus query");
    }
    if malformed > 0 {
        println!("{malformed} snapshot files or entries that are malformed or duplicated");
    }
    for (spec, count) in STAGES.iter().zip(&counts) {
        if !wanted.iter().any(|w| w == spec.name) {
            continue;
        }
        println!(
            "{:<7} matched {}, differing {}, not yet {}, not applicable {}",
            spec.name, count.matched, count.differing, count.not_yet, count.not_applicable
        );
        let path = out_dir.join(format!("{}.txt", spec.name));
        std::fs::write(&path, &count.differences).expect("write the differences");
    }
    let differing: usize = STAGES
        .iter()
        .zip(&counts)
        .filter(|(spec, _)| wanted.iter().any(|w| w == spec.name))
        .map(|(_, count)| count.differing)
        .sum();
    if differing > 0 || missing > 0 || unused > 0 || malformed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
