//! The command line. It is read by hand: `-O` belongs to the input before it,
//! and the errors can say what to write instead.

use crate::failure::{Failure, Result};

pub const USAGE: &str = "\
nq: query anything with NQL

usage:
  nq QUERY [INPUT…] [-o OUTPUT]   run a query
  nq schema [INPUT…]              what there is to query: names, fields, links
  nq explain QUERY [INPUT…]       the plan, with what each source is asked to do
  nq why QUERY [INPUT…] PATH      the source rows and fields a value came from
  nq run [VIEW…]                  keep the views of nq.yaml current
  nq status [VIEW…]               where the views' states are, and what they hold
  nq packages [NAME]              the packages, their options and types
  nq functions [NAME]             the functions, each with an example
  nq serve [INPUT…]               answer queries over the Postgres protocol
  nq repl [INPUT…]                an interactive prompt (also `nq` alone)

INPUT is a path, `-` for standard input, or a URL: app.ndjson, .  (a git
repository), shop.db, postgres://localhost/shop. `name=INPUT` names it,
`package:INPUT` says how to read it, `?option=value` or -O sets its options.
One unnamed input is `it`.

PATH leads into the result: names of fields, and in a list the id of an element
(as -t changes shows it), [n] for a position or [field=value]: 1.spent,
[0].total, [name=Ann].orders

serve asks every client for the password NQ_PASSWORD, where it is set.

options:
  -o, --output OUTPUT       write the result there: out.parquet, a sink of nq.yaml
  -t, --to FORMAT           json (default), ndjson, csv, table, raw, changes
  -O NAME=VALUE             an option of the input before it (or of -o)
  -f, --file FILE           read the query from FILE
      --arg NAME=TEXT       bind NAME to a text
      --json-arg NAME=JSON  bind NAME to a JSON value
      --type                print the result's type, without running
      --follow              keep the result current as the inputs change (Ctrl-C ends)
      --final               follow: each row once, when it can no longer change
      --every TIME          follow -o: how often a file is written again (1s);
                            commit: each commit of a source by itself
      --once                run: end when every source has caught up
      --state PLACE         follow -o: go on from there after a restart
      --rebuild             run: forget the views' states and start them over
      --time                say where the time went
      --config FILE         use this nq.yaml
      --no-config           use no nq.yaml
      --full                explain: the whole plan, with every type
      --listen ADDR         serve: where to listen (127.0.0.1:5433)
      --http ADDR           serve: answer HTTP there too
      --color WHEN          auto (default), always, never
  -h, --help                this help
  -V, --version             the version

exit codes: 1 a source or sink failed, 2 the query is wrong, 3 it failed running
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Query,
    Schema,
    Explain,
    Why,
    Serve,
    Packages,
    Functions,
    Repl,
    Run,
    Status,
    Help,
    Version,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Ndjson,
    Csv,
    Table,
    Raw,
    /// A log of changes, as the `changes` package writes one.
    Changes,
}

impl Format {
    pub fn parse(text: &str) -> Result<Format> {
        Ok(match text {
            "json" => Format::Json,
            "ndjson" | "jsonl" => Format::Ndjson,
            "csv" => Format::Csv,
            "table" => Format::Table,
            "raw" => Format::Raw,
            "changes" => Format::Changes,
            other => {
                return Err(Failure::wrong(format!(
                    "-t takes json, ndjson, csv, table, raw or changes, not '{other}' \
                     (to write a file, use -o)"
                )))
            }
        })
    }
}

/// `[NAME=]LOCATION` with the `-O` options that follow it.
#[derive(Clone, Debug, Default)]
pub struct InputArg {
    pub name: Option<String>,
    pub location: String,
    pub options: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Auto,
    Always,
    Never,
}

#[derive(Clone, Debug)]
pub enum Config {
    Discover,
    File(String),
    None,
}

/// A value bound by `--arg` or `--json-arg`.
#[derive(Clone, Debug)]
pub struct Bound {
    pub name: String,
    pub text: String,
    pub json: bool,
}

#[derive(Clone, Debug)]
pub struct Args {
    pub command: Command,
    /// The query, or the name `packages` and `functions` ask about.
    pub query: Option<String>,
    pub inputs: Vec<InputArg>,
    pub output: Option<String>,
    pub output_options: Vec<(String, String)>,
    pub format: Option<Format>,
    pub file: Option<String>,
    pub bound: Vec<Bound>,
    pub show_type: bool,
    pub follow: bool,
    pub final_rows: bool,
    pub every: Option<String>,
    pub once: bool,
    /// `run`: forget the views' states and write their places anew.
    pub rebuild: bool,
    /// `--follow`: where its state is kept.
    pub state: Option<String>,
    /// The views `run` keeps; none: all.
    pub views: Vec<String>,
    pub time: bool,
    pub config: Config,
    pub color: Color,
    pub full: bool,
    /// The path `nq why` asks about.
    pub path: Option<String>,
    pub listen: Option<String>,
    pub http: Option<String>,
}

pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    let first = chars.next();
    first.is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn pair(flag: &str, text: &str) -> Result<(String, String)> {
    let (name, value) = text
        .split_once('=')
        .ok_or_else(|| Failure::wrong(format!("{flag} takes NAME=VALUE, not '{text}'")))?;
    Ok((name.to_string(), value.to_string()))
}

pub fn input(text: String) -> InputArg {
    match text.split_once('=') {
        Some((name, location)) if is_name(name) => InputArg {
            name: Some(name.to_string()),
            location: location.to_string(),
            options: Vec::new(),
        },
        _ => InputArg {
            name: None,
            location: text,
            options: Vec::new(),
        },
    }
}

pub fn parse(arguments: Vec<String>) -> Result<Args> {
    let mut args = Args {
        command: Command::Query,
        query: None,
        inputs: Vec::new(),
        output: None,
        output_options: Vec::new(),
        format: None,
        file: None,
        bound: Vec::new(),
        show_type: false,
        follow: false,
        final_rows: false,
        every: None,
        once: false,
        rebuild: false,
        state: None,
        views: Vec::new(),
        time: false,
        config: Config::Discover,
        color: Color::Auto,
        path: None,
        full: false,
        listen: None,
        http: None,
    };
    let mut positional: Vec<String> = Vec::new();
    // The options of each positional argument, and of the output where `-o`
    // came last.
    let mut options: Vec<(usize, (String, String))> = Vec::new();
    let mut after_output = false;
    let mut literal = false;
    let mut rest = arguments.into_iter();
    while let Some(argument) = rest.next() {
        // A query may start with `-`, as `-1`; a flag is a `-` and a letter.
        let flag = !literal
            && argument.len() > 1
            && argument.starts_with('-')
            && argument[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '-');
        if !flag {
            positional.push(argument);
            after_output = false;
            continue;
        }
        if argument == "--" {
            literal = true;
            continue;
        }
        // `--name=value`, and `-ovalue`.
        let (name, mut attached) = match argument.split_once('=') {
            Some((name, value)) if argument.starts_with("--") => {
                (name.to_string(), Some(value.to_string()))
            }
            _ if !argument.starts_with("--") && argument.len() > 2 => {
                (argument[..2].to_string(), Some(argument[2..].to_string()))
            }
            _ => (argument.clone(), None),
        };
        let mut value = || {
            attached
                .take()
                .or_else(|| rest.next())
                .ok_or_else(|| Failure::wrong(format!("{name} takes a value")))
        };
        match name.as_str() {
            "-o" | "--output" => {
                args.output = Some(value()?);
                after_output = true;
            }
            "-t" | "--to" => args.format = Some(Format::parse(&value()?)?),
            "-O" | "--option" => {
                let option = pair("-O", &value()?)?;
                if after_output {
                    args.output_options.push(option);
                } else {
                    options.push((positional.len(), option));
                }
            }
            "-f" | "--file" => args.file = Some(value()?),
            "--arg" | "--json-arg" => {
                let json = name == "--json-arg";
                let (bound, text) = pair(&name, &value()?)?;
                args.bound.push(Bound {
                    name: bound,
                    text,
                    json,
                });
            }
            "--config" => args.config = Config::File(value()?),
            "--color" => {
                args.color = match value()?.as_str() {
                    "auto" => Color::Auto,
                    "always" => Color::Always,
                    "never" => Color::Never,
                    other => {
                        return Err(Failure::wrong(format!(
                            "--color takes auto, always or never, not '{other}'"
                        )))
                    }
                }
            }
            "--no-config" => args.config = Config::None,
            "--type" => args.show_type = true,
            "--full" => args.full = true,
            "--listen" => args.listen = Some(value()?),
            "--http" => args.http = Some(value()?),
            "--follow" => args.follow = true,
            "--final" => args.final_rows = true,
            "--every" => args.every = Some(value()?),
            "--once" => args.once = true,
            "--rebuild" => args.rebuild = true,
            "--state" => args.state = Some(value()?),
            "--time" => args.time = true,
            "-h" | "--help" => args.command = Command::Help,
            "-V" | "--version" => args.command = Command::Version,
            other => {
                return Err(Failure::wrong(format!(
                    "no option '{other}' (nq --help lists them)"
                )))
            }
        }
        if attached.is_some() {
            return Err(Failure::wrong(format!("{name} takes no value")));
        }
    }
    if matches!(args.command, Command::Help | Command::Version) {
        return Ok(args);
    }
    // The subcommand, the query, then the inputs.
    let mut first = 0;
    let command = positional.first().map(String::as_str);
    args.command = match command {
        Some("schema") => Command::Schema,
        Some("explain") => Command::Explain,
        Some("why") => Command::Why,
        Some("packages") => Command::Packages,
        Some("functions") => Command::Functions,
        Some("repl") => Command::Repl,
        Some("help") => Command::Help,
        Some("serve") => Command::Serve,
        Some("run") => Command::Run,
        Some("status") => Command::Status,
        None if args.file.is_none() => Command::Repl,
        _ => Command::Query,
    };
    if args.command != Command::Query && !positional.is_empty() {
        first = 1;
    }
    let takes_query = matches!(
        args.command,
        Command::Query | Command::Explain | Command::Why | Command::Packages | Command::Functions
    );
    if takes_query && args.file.is_none() {
        args.query = positional.get(first).cloned();
        if args.query.is_some() {
            first += 1;
        }
    }
    // The path is what `why` ends with.
    if args.command == Command::Why {
        if positional.len() <= first {
            return Err(Failure::wrong("nq why QUERY [INPUT…] PATH"));
        }
        args.path = positional.pop();
    }
    if matches!(args.command, Command::Run | Command::Status) {
        if !args.inputs.is_empty() || !options.is_empty() || args.query.is_some() {
            return Err(Failure::wrong(
                "nq run and nq status take the names of views",
            ));
        }
        let extra = args.output.is_some() || args.format.is_some() || args.file.is_some();
        if extra || args.follow {
            return Err(Failure::wrong(
                "nq run takes what to do from nq.yaml: no -o, -t, -f or --follow",
            ));
        }
        args.views = positional.split_off(first);
    }
    if args.final_rows && !args.follow {
        return Err(Failure::wrong("--final goes with --follow"));
    }
    if args.once && args.command != Command::Run {
        return Err(Failure::wrong("--once is an option of nq run"));
    }
    if args.rebuild && args.command != Command::Run && args.state.is_none() {
        return Err(Failure::wrong("--rebuild is an option of nq run"));
    }
    if args.state.is_some() && !(args.follow && args.output.is_some()) {
        return Err(Failure::wrong("--state goes with --follow and -o"));
    }
    let placed = args.output.is_some() || args.format == Some(Format::Changes);
    if args.every.is_some() && !(args.follow && placed) {
        return Err(Failure::wrong(
            "--every goes with --follow and -o or -t changes",
        ));
    }
    for (index, text) in positional.into_iter().enumerate().skip(first) {
        let mut input = input(text);
        input.options = options
            .iter()
            .filter(|(after, _)| *after == index + 1)
            .map(|(_, option)| option.clone())
            .collect();
        args.inputs.push(input);
    }
    if options.iter().any(|(after, _)| *after <= first) {
        return Err(Failure::wrong("-O sets an option of the input before it"));
    }
    if args.command != Command::Serve && (args.listen.is_some() || args.http.is_some()) {
        return Err(Failure::wrong(
            "--listen and --http are options of nq serve",
        ));
    }
    if args.command != Command::Explain && args.full {
        return Err(Failure::wrong("--full is an option of nq explain"));
    }
    Ok(args)
}
