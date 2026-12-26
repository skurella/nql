//! Runs the examples of the guide (`rust/guide/`), as its README says.
//!
//! `UPDATE_GUIDE=1` writes what the commands print into the pages.
//! `GUIDE_PAGE=nq.md` runs the pages whose path holds that.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The directory the copy of the examples is shown as in output.
const SHOWN: &str = "/examples";

struct Block {
    /// The info string: `console no-run`.
    info: String,
    /// The line of the fence, from 1.
    line: usize,
    body: Vec<String>,
}

struct Page {
    /// From `rust/`: `guide/docs/nq.md`.
    name: String,
    path: PathBuf,
    front: Vec<(String, String)>,
    blocks: Vec<Block>,
}

impl Page {
    fn front(&self, key: &str) -> Option<&str> {
        let found = self.front.iter().find(|(k, _)| k == key);
        found.map(|(_, value)| value.as_str())
    }
}

fn root() -> PathBuf {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"));
    crates.ancestors().nth(2).expect("rust/").to_path_buf()
}

fn read_page(root: &Path, path: PathBuf) -> Page {
    let text = fs::read_to_string(&path).expect("a page");
    let name = path.strip_prefix(root).expect("in rust/");
    let name = name.to_string_lossy().into_owned();
    let lines: Vec<&str> = text.lines().collect();
    let mut front = Vec::new();
    let mut at = 0;
    if lines.first() == Some(&"---") {
        at = 1;
        while at < lines.len() && lines[at] != "---" {
            if let Some((key, value)) = lines[at].split_once(':') {
                front.push((key.trim().to_string(), value.trim().to_string()));
            }
            at += 1;
        }
    }
    let mut blocks = Vec::new();
    while at < lines.len() {
        let trimmed = lines[at].trim_start();
        let ticks = trimmed.chars().take_while(|c| *c == '`').count();
        if ticks < 3 {
            at += 1;
            continue;
        }
        let info = trimmed[ticks..].trim().to_string();
        let indent = lines[at].len() - trimmed.len();
        let line = at + 1;
        let fence = "`".repeat(ticks);
        let mut body = Vec::new();
        at += 1;
        while at < lines.len() && lines[at].trim() != fence {
            body.push(lines[at].get(indent..).unwrap_or("").to_string());
            at += 1;
        }
        at += 1;
        blocks.push(Block { info, line, body });
    }
    Page {
        name,
        path,
        front,
        blocks,
    }
}

fn pages() -> Vec<Page> {
    let root = root();
    let only = std::env::var("GUIDE_PAGE").unwrap_or_default();
    let mut paths = Vec::new();
    for directory in ["guide/docs", "guide/tutorials"] {
        let Ok(entries) = fs::read_dir(root.join(directory)) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("an entry").path();
            let is_page = path.extension().is_some_and(|e| e == "md");
            if is_page && path.to_string_lossy().contains(&only) {
                paths.push(path);
            }
        }
    }
    paths.sort();
    paths.into_iter().map(|p| read_page(&root, p)).collect()
}

/// A temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let name: String = name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        let path = std::env::temp_dir().join(format!("nq-guide-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a temporary directory");
        Scratch(path.canonicalize().expect("it is there"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a directory");
    for entry in fs::read_dir(from).expect("the examples") {
        let entry = entry.expect("an entry");
        let name = entry.file_name();
        // What a user's own run of the examples leaves.
        if ["shop.db", "project", "out"].iter().any(|n| name == *n) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            copy(&path, &to.join(name));
        } else {
            fs::copy(&path, to.join(name)).expect("a copy");
        }
    }
}

/// A copy of `rust/examples` with what its pages need made in it.
fn examples(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    let examples = root().join("examples");
    copy(&examples, &scratch.0);
    let sql = fs::read_to_string(examples.join("shop.sql")).expect("shop.sql");
    let database = rusqlite::Connection::open(scratch.0.join("shop.db")).expect("shop.db");
    database.execute_batch(&sql).expect("shop.sql loads");
    drop(database);
    let made = Command::new("sh")
        .args(["make-project.sh", "project"])
        .current_dir(&scratch.0)
        .status()
        .expect("sh");
    assert!(made.success(), "make-project.sh fails");
    scratch
}

/// A database of one page's own, loaded with shop.sql.
struct Database {
    server: String,
    name: String,
    url: String,
}

impl Database {
    fn new(server: &str) -> Database {
        let name = format!("nq_guide_{}", std::process::id());
        let base = server.rsplit_once('/').expect("a URL with a database").0;
        let url = format!("{base}/{name}");
        let mut admin = postgres::Client::connect(server, postgres::NoTls).expect("Postgres");
        admin
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name}"))
            .expect("drop");
        admin
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .expect("create");
        let mut shop = postgres::Client::connect(&url, postgres::NoTls).expect("the database");
        let sql = fs::read_to_string(root().join("examples/shop.sql")).expect("shop.sql");
        shop.batch_execute(&sql).expect("shop.sql loads");
        Database {
            server: server.to_string(),
            name,
            url,
        }
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Ok(mut admin) = postgres::Client::connect(&self.server, postgres::NoTls) {
            // A page that follows may leave a replication slot, which keeps
            // its database.
            let _ = admin.batch_execute(&format!(
                "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
                 WHERE database = '{}'",
                self.name
            ));
            let _ = admin.batch_execute(&format!("DROP DATABASE {} WITH (FORCE)", self.name));
        }
    }
}

/// Whether a command goes on after `text`: an open quote or a last `\`.
fn unfinished(text: &str) -> bool {
    let mut quote = None;
    let mut escaped = false;
    for c in text.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => escaped = true,
            (None, '\'' | '"') => quote = Some(c),
            _ => {}
        }
    }
    quote.is_some() || escaped
}

/// The commands of a console block, each with the range of its output's lines.
fn commands(body: &[String]) -> Vec<(String, std::ops::Range<usize>)> {
    let mut commands = Vec::new();
    let mut at = 0;
    while at < body.len() {
        let Some(first) = body[at].strip_prefix("$ ") else {
            at += 1;
            continue;
        };
        let mut command = first.to_string();
        at += 1;
        while unfinished(&command) && at < body.len() {
            command.push('\n');
            command.push_str(&body[at]);
            at += 1;
        }
        let start = at;
        while at < body.len() && !body[at].starts_with("$ ") {
            at += 1;
        }
        commands.push((command, start..at));
    }
    commands
}

/// Whether `actual` is what `expected` shows, where `...` stands for any lines.
fn matches(expected: &[String], actual: &[String]) -> bool {
    match expected.split_first() {
        None => actual.is_empty(),
        Some((first, rest)) if first.trim() == "..." => {
            (0..=actual.len()).any(|skipped| matches(rest, &actual[skipped..]))
        }
        Some((first, rest)) => actual
            .split_first()
            .is_some_and(|(line, after)| line == first.trim_end() && matches(rest, after)),
    }
}

/// What `command` prints in `directory`, its errors among its output.
fn run(command: &str, directory: &Path, database: Option<&Database>) -> Vec<String> {
    let nq = Path::new(env!("CARGO_BIN_EXE_nq"));
    let bin = nq.parent().expect("a directory");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![bin.to_path_buf()];
    paths.extend(std::env::split_paths(&path));
    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(format!("exec 2>&1\n{command}"))
        .current_dir(directory)
        .env("PATH", std::env::join_paths(paths).expect("a PATH"))
        .env("HOME", directory)
        .env("NQ_HISTORY", "")
        .env_remove("NO_COLOR")
        .stdin(Stdio::null());
    if let Some(database) = database {
        shell.env("SHOP_URL", &database.url);
    }
    let output = shell.output().expect("sh");
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.replace(&directory.to_string_lossy().into_owned(), SHOWN);
    let mut lines: Vec<String> = text.lines().map(|l| l.trim_end().to_string()).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// Runs the console blocks of `page`; with `update`, writes what differs.
fn console(page: &Page, database: Option<&Database>, update: bool, wrong: &mut Vec<String>) {
    let blocks: Vec<&Block> = page.blocks.iter().filter(|b| b.info == "console").collect();
    if blocks.is_empty() {
        return;
    }
    let directory = examples(&page.name);
    let mut text: Vec<String> = fs::read_to_string(&page.path)
        .expect("a page")
        .lines()
        .map(str::to_string)
        .collect();
    let mut changes: Vec<(std::ops::Range<usize>, Vec<String>)> = Vec::new();
    for block in blocks {
        for (command, output) in commands(&block.body) {
            let mut expected = block.body[output.clone()].to_vec();
            while expected.last().is_some_and(|l| l.trim().is_empty()) {
                expected.pop();
            }
            let actual = run(&command, &directory.0, database);
            if matches(&expected, &actual) {
                continue;
            }
            if update {
                // The body starts on the line after the fence.
                let lines = block.line + output.start..block.line + output.end;
                changes.push((lines, actual));
            } else {
                wrong.push(format!(
                    "{}:{}: $ {command}\n--- the page shows\n{}\n--- it prints\n{}\n",
                    page.name,
                    block.line,
                    expected.join("\n"),
                    actual.join("\n")
                ));
            }
        }
    }
    if !changes.is_empty() {
        for (lines, actual) in changes.into_iter().rev() {
            text.splice(lines, actual);
        }
        fs::write(&page.path, text.join("\n") + "\n").expect("the page");
    }
}

/// Parses `nql` blocks and reads `# nq.yaml` blocks.
fn blocks(page: &Page, wrong: &mut Vec<String>) {
    for (index, block) in page.blocks.iter().enumerate() {
        let at = format!("{}:{}", page.name, block.line);
        let text = block.body.join("\n");
        let mut words = block.info.split_whitespace();
        match words.next() {
            Some("nql") => {
                let whole = nql::syntax::parser::parse(&text);
                // A block may show several queries, a blank line between them.
                let parts = text.split("\n\n").filter(|p| !p.trim().is_empty());
                let apart = parts.map(nql::syntax::parser::parse).find_map(Result::err);
                if let (Err(error), Some(_)) = (whole, apart) {
                    wrong.push(format!("{at}: the query does not parse: {error}"));
                }
            }
            Some("yaml") if block.body.first().is_some_and(|l| l == "# nq.yaml") => {
                let scratch = Scratch::new(&format!("{}-{index}", page.name));
                fs::write(scratch.0.join("nq.yaml"), &text).expect("nq.yaml");
                let printed = run("nq 1", &scratch.0, None);
                if printed != ["1"] {
                    wrong.push(format!("{at}: {}", printed.join("\n")));
                }
            }
            None => wrong.push(format!(
                "{at}: a block without a language would be run as Rust; say which it is"
            )),
            _ => {}
        }
    }
}

/// `rust` blocks are doc tests of the crate the page names, which includes the
/// page: `#[cfg(doctest)] #[doc = include_str!("…")] pub struct Guide;`.
fn rust(page: &Page, wrong: &mut Vec<String>) {
    let runs = page.blocks.iter().any(|b| {
        let mut words = b.info.split([' ', ',']);
        words.next() == Some("rust") && !words.any(|w| w == "ignore")
    });
    let Some(name) = page.front("rust-crate") else {
        if runs {
            wrong.push(format!("{}: rust blocks and no 'rust-crate'", page.name));
        }
        return;
    };
    let library = root().join("crates").join(name).join("src/lib.rs");
    let text = fs::read_to_string(&library).unwrap_or_default();
    if !text.contains(&format!("include_str!(\"../../../{}\")", page.name)) {
        wrong.push(format!(
            "{}: crates/{name}/src/lib.rs does not include it, so nothing runs its rust blocks",
            page.name
        ));
    }
}

#[test]
fn the_guide_examples_run() {
    let update = std::env::var_os("UPDATE_GUIDE").is_some();
    let server = std::env::var("NQL_TEST_POSTGRES").ok();
    let mut wrong = Vec::new();
    for page in pages() {
        for key in ["title", "summary", "order"] {
            if page.front(key).is_none() {
                wrong.push(format!("{}: no '{key}' in its frontmatter", page.name));
            }
        }
        blocks(&page, &mut wrong);
        rust(&page, &mut wrong);
        let needs_postgres = page.front("needs") == Some("postgres");
        match (&server, needs_postgres) {
            (None, true) => println!("skipped {}: NQL_TEST_POSTGRES is not set", page.name),
            (Some(server), true) => {
                let database = Database::new(server);
                console(&page, Some(&database), update, &mut wrong);
            }
            (_, false) => console(&page, None, update, &mut wrong),
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn a_console_block_is_read_as_commands_and_their_output() {
    let body: Vec<String> = [
        "$ nq 'a.{",
        "  b}' x",
        "one",
        "...",
        "$ echo \\",
        "  hi",
        "hi",
    ]
    .map(String::from)
    .to_vec();
    let found = commands(&body);
    assert_eq!(found[0], ("nq 'a.{\n  b}' x".to_string(), 2..4));
    assert_eq!(found[1], ("echo \\\n  hi".to_string(), 6..7));
    let lines = |t: &str| t.lines().map(String::from).collect::<Vec<_>>();
    assert!(matches(&lines("one\n...\nfour"), &lines("one\ntwo\nfour")));
    assert!(!matches(&lines("one\n..."), &lines("two")));
}
