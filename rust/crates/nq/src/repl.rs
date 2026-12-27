//! `nq` alone: an interactive prompt with history and completion.

mod complete;

use nql::syntax::names;
use std::cell::RefCell;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::rc::Rc;

use nql::package::Run;
use rustyline::error::ReadlineError;
use rustyline::validate::{ValidationContext, ValidationResult, Validator};
use rustyline::{CompletionType, Config, Editor};

pub use complete::open_at;

use crate::args::{self, Args, Format};
use crate::failure::{Failure, Result};
use crate::layout::Paint;
use crate::workspace::Workspace;
use crate::{output, schema};

const HELP: &str = "\
  a query                 run it
  :schema [NAME]          what there is, or one name's fields
  :type QUERY             the type of its result
  :explain QUERY          the plan, with what each source is asked
  :let NAME = QUERY       name a query
  :open [NAME=]INPUT      add an input
  :to FORMAT              json, ndjson, csv, table or raw
  :quit                   leave (also Ctrl-D)
Tab completes names, fields after a dot and functions. A query goes on to the
next line until its brackets close.";

struct State {
    workspace: Workspace,
    paint: Paint,
    format: Format,
}

impl State {
    fn show(&mut self, query: &str) -> Result<()> {
        let prepared = self.workspace.prepare(query)?;
        let run = Run::new();
        crate::interrupt(&run);
        let result = output::print(
            &self.workspace.session,
            &prepared,
            self.format,
            self.paint,
            &run,
        );
        crate::uninterrupted();
        match result {
            Err(_) if run.is_cancelled() => Err(Failure::source("interrupted")),
            other => other,
        }
    }

    /// `:command rest`; false to leave.
    fn command(&mut self, line: &str) -> Result<bool> {
        let (command, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let needs = |what: &str| Failure::wrong(format!("{command} takes {what}"));
        match command {
            ":quit" | ":q" | ":exit" => return Ok(false),
            ":help" | ":h" | ":?" => println!("{HELP}"),
            ":schema" | ":s" => {
                if rest.is_empty() {
                    for failure in self.workspace.open_all() {
                        eprintln!("error: {}", nql::package::redact(&failure.message));
                    }
                    let text = schema::describe(&self.workspace.session, &[], self.paint)?;
                    print!("{text}");
                } else {
                    let prepared = self.workspace.prepare(rest)?;
                    print!(
                        "{}",
                        schema::type_text(&self.workspace.session, prepared.ty(), self.paint)
                    );
                }
            }
            ":type" | ":t" => {
                if rest.is_empty() {
                    return Err(needs("a query"));
                }
                let prepared = self.workspace.prepare(rest)?;
                print!(
                    "{}",
                    schema::type_text(&self.workspace.session, prepared.ty(), self.paint)
                );
            }
            ":explain" | ":e" => {
                if rest.is_empty() {
                    return Err(needs("a query"));
                }
                let prepared = self.workspace.prepare(rest)?;
                print!("{}", crate::explain::explain(&prepared, rest, self.paint));
            }
            ":let" => {
                let (name, query) = rest
                    .split_once('=')
                    .map(|(name, query)| (name.trim(), query))
                    .filter(|(name, _)| {
                        args::is_name(name) || names::quoted_len(name) == Some(name.len())
                    })
                    .ok_or_else(|| needs("NAME = QUERY"))?;
                self.workspace
                    .name_query(&names::unquoted(name), query.trim())?;
            }
            ":open" | ":o" => {
                if rest.is_empty() {
                    return Err(needs("[NAME=]INPUT"));
                }
                let name = self.workspace.open_more(rest)?;
                println!("opened {name}");
            }
            ":to" => self.format = Format::parse(rest)?,
            other => {
                return Err(Failure::wrong(format!(
                    "no command {other}; :help lists them"
                )))
            }
        }
        std::io::stdout().flush()?;
        Ok(true)
    }

    fn line(&mut self, line: &str) -> Result<bool> {
        if line.starts_with(':') {
            return self.command(line);
        }
        self.show(line)?;
        Ok(true)
    }
}

/// The helper rustyline asks for completion and for whether a line is whole.
struct Helper(Rc<RefCell<State>>);

impl Validator for Helper {
    fn validate(&self, context: &mut ValidationContext) -> rustyline::Result<ValidationResult> {
        let input = context.input();
        // An empty last line gives up on closing it.
        let open = open_at(input).is_some_and(|(what, _)| !matches!(what, '"' | '`'));
        Ok(if open && !input.ends_with('\n') {
            ValidationResult::Incomplete
        } else {
            ValidationResult::Valid(None)
        })
    }
}

impl rustyline::hint::Hinter for Helper {
    type Hint = String;
}

impl rustyline::highlight::Highlighter for Helper {}

impl rustyline::Helper for Helper {}

impl rustyline::completion::Completer for Helper {
    type Candidate = String;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _context: &rustyline::Context<'_>,
    ) -> rustyline::Result<(usize, Vec<String>)> {
        let mut state = self.0.borrow_mut();
        Ok(complete::complete(&mut state.workspace, line, pos))
    }
}

fn history() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NQ_HISTORY") {
        return (!path.is_empty()).then(|| PathBuf::from(path));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".nq_history"))
}

pub fn run(args: Args) -> Result<()> {
    let terminal = std::io::stdin().is_terminal();
    if !terminal && args.command != args::Command::Repl {
        return Err(Failure::wrong(
            "no query: nq QUERY [INPUT…]  (to see what is piped in: nq it)",
        ));
    }
    let paint = crate::paint(args.color, std::io::stdout().is_terminal());
    let mut workspace = Workspace::new(&args)?;
    workspace.keep_stdin();
    let names = workspace.names();
    let format = args.format.unwrap_or(Format::Json);
    let state = Rc::new(RefCell::new(State {
        workspace,
        paint,
        format,
    }));
    if terminal {
        eprintln!(
            "nq {}: :help for commands, Ctrl-D to leave",
            env!("CARGO_PKG_VERSION")
        );
        if names.is_empty() {
            eprintln!("nothing is open yet: :open INPUT, as :open .");
        } else {
            eprintln!("names: {}", names.join(", "));
        }
    }
    let config = Config::builder()
        .completion_type(CompletionType::List)
        .build();
    let mut editor: Editor<Helper, _> =
        Editor::with_config(config).map_err(|e| Failure::source(e.to_string()))?;
    editor.set_helper(Some(Helper(state.clone())));
    let history = history().filter(|_| terminal);
    if let Some(path) = &history {
        // There is none the first time.
        let _ = editor.load_history(path);
    }
    let mut failed = None;
    loop {
        match editor.readline("nq> ") {
            Ok(line) => {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let _ = editor.add_history_entry(line);
                let outcome = state.borrow_mut().line(line);
                match outcome {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(failure) => {
                        eprintln!("error: {}", nql::package::redact(&failure.message));
                        failed = Some(failure.code);
                    }
                }
            }
            Err(ReadlineError::Interrupted) => continue,
            Err(ReadlineError::Eof) => break,
            Err(error) => return Err(Failure::source(error.to_string())),
        }
    }
    if let Some(path) = &history {
        if let Err(error) = editor.save_history(path) {
            eprintln!("error: history not saved to {}: {error}", path.display());
        }
    }
    // A script piped in fails where a line of it did.
    match failed.filter(|_| !terminal) {
        Some(code) => Err(Failure {
            code,
            message: String::new(),
            cause: None,
        }),
        None => Ok(()),
    }
}
