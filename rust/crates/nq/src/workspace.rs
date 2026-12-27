//! The session a command runs in: the packages, the configuration and the
//! inputs. A configured source is opened only when a query names it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Cursor, IsTerminal};
use std::path::Path;
use std::time::{Duration, Instant};

use nql::package::expand_environment;
use nql::package::prelude::*;
use nql::plan::dynamic::is_dynamic;
use nql::session::{Error, ErrorKind, Prepared, Session};
use nql::syntax::parser::parse;
use nql::types::element::Kind;
use nql::types::syntax::cast_target_syntax;

use crate::args::{Args, Bound, Command, Config as ConfigChoice, InputArg};
use crate::config::{Config, Place};
use crate::failure::{Failure, Result};
use crate::inputs::{self, Target};
use crate::refs::Refs;

/// A session with every package of this repository.
pub fn session() -> Session {
    with_features(Session::new())
        .with(nql_json::package())
        .with(nql_csv::package())
        .with(nql_arrow::parquet())
        .with(nql_arrow::package())
        .with(nql_sqlite::package())
        .with(nql_postgres::package())
        .with(nql_git::package())
        .with(nql_changes::package())
        .with(nql::package::clock::package())
        .with(nql_fs::package())
}

/// The packages a feature of the build leaves out.
fn with_features(session: Session) -> Session {
    #[cfg(feature = "kafka")]
    let session = session.with(nql_kafka::package());
    session
}

/// A failed input, where the query looks like the file that was meant.
fn misplaced(mut failure: Failure, query: Option<&str>) -> Failure {
    if let Some(query) = query.filter(|q| Path::new(q).is_file()) {
        failure.message.push_str(&format!(
            "\n'{query}' is a file, and the query comes first: nq it {query}"
        ));
    }
    failure
}

/// Whether `name` can name the whole of an input of type `ty` without taking
/// the place of one of its fields: a list's name can, and a struct's where it
/// has no such field. What a dynamic document holds is not known.
fn hides_nothing(ty: &NqlType, name: &str) -> bool {
    match &ty.kind {
        Kind::List(_) => true,
        Kind::Struct(record) => !record.has_field(name) && record.link(name).is_none(),
        Kind::Primitive(_) => !is_dynamic(ty),
    }
}

/// A named query read as a source.
struct Query(Prepared);

impl Reader for Query {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> nql::package::Result<Batches> {
        let value = self
            .0
            .run_in(run.clone())
            .map_err(|error| PackageError::new(error.message))?;
        Ok(Batches::of_value(value))
    }

    fn describe(&self, _request: &Request) -> String {
        "a named query".to_string()
    }
}

pub struct Workspace {
    pub session: Session,
    pub config: Option<Config>,
    /// The names bound from the command line.
    pub bound: Vec<String>,
    /// The configured sources that are open, and the links and queries added.
    opened: HashSet<String>,
    linked: HashSet<String>,
    /// What each source that was opened was opened from, by its name.
    pub targets: BTreeMap<String, Target>,
    /// The queries being made sources.
    expanding: HashSet<String>,
    defined: HashSet<String>,
    /// Whether standard input may still become `it`.
    stdin_free: bool,
    has_inputs: bool,
    follow: bool,
    /// The types a view's state remembers of sources that infer theirs.
    remembered: HashMap<String, String>,
    /// How long opening sources took.
    pub opening: Duration,
}

fn load_config(choice: &ConfigChoice) -> Result<Option<Config>> {
    let here = std::env::current_dir().map_err(|e| Failure::source(e.to_string()))?;
    let path = match choice {
        ConfigChoice::None => None,
        ConfigChoice::File(file) => Some(here.join(file)),
        ConfigChoice::Discover => Config::discover(&here),
    };
    path.map(|path| Config::load(&path, &here)).transpose()
}

impl Workspace {
    pub fn new(args: &Args) -> Result<Workspace> {
        Workspace::of(args, load_config(&args.config)?)
    }

    /// A workspace over a configuration that was read before.
    pub fn of(args: &Args, config: Option<Config>) -> Result<Workspace> {
        let mut workspace = Workspace {
            session: session(),
            config,
            bound: Vec::new(),
            opened: HashSet::new(),
            targets: BTreeMap::new(),
            linked: HashSet::new(),
            expanding: HashSet::new(),
            defined: HashSet::new(),
            stdin_free: true,
            has_inputs: !args.inputs.is_empty(),
            follow: args.follow || args.command == Command::Run,
            remembered: HashMap::new(),
            opening: Duration::ZERO,
        };
        if let Some(config) = &workspace.config {
            let session = &workspace.session;
            config.check(|name| {
                matches!(name, "list" | "struct") || session.parse_type(name).is_ok()
            })?;
        }
        workspace.name_types()?;
        let start = Instant::now();
        let query = args.query.as_deref();
        workspace.open_inputs(&args.inputs, query)?;
        for bound in &args.bound {
            workspace.bind_value(bound)?;
        }
        workspace.opening += start.elapsed();
        Ok(workspace)
    }

    fn name_types(&mut self) -> Result<()> {
        let Some(config) = &self.config else {
            return Ok(());
        };
        for (name, entry) in &config.types {
            let fail = |message: &str| config.fail(entry.line, &format!("types.{name}"), message);
            let ty = self
                .session
                .parse_type(&entry.value)
                .map_err(|e| fail(&e.message))?;
            let primitive = ty.kind.as_primitive().filter(|_| !ty.optional);
            let primitive = primitive.ok_or_else(|| {
                fail("a type named here is a primitive type, without '?', list or struct")
            })?;
            self.session.name_type(name, primitive.clone());
        }
        Ok(())
    }

    fn open_target(&mut self, name: &str, target: Target) -> std::result::Result<(), Error> {
        self.targets.insert(name.to_string(), target.clone());
        let mut options = target.options;
        // Lines are waited for; a `.json` document and a packed file are read.
        let document = |end: &str| {
            let location = options.text("location").or_else(|| options.text("path"));
            location.is_some_and(|location| location.to_ascii_lowercase().ends_with(end))
        };
        let lines = !document(".json") && !document(".gz");
        if self.follow && target.package == "json" && lines {
            options = options.with("follow", true);
        }
        let packages = inputs::manifests(&self.session);
        if !packages.iter().any(|m| m.name == target.package) {
            let names: Vec<&str> = packages.iter().map(|m| m.name.as_str()).collect();
            let message = format!(
                "no package '{}'; the packages are {}",
                target.package,
                names.join(", ")
            );
            return Err(Error::new(ErrorKind::Session, message));
        }
        self.session.open(name, &target.package, options)?;
        Ok(())
    }

    fn open_inputs(&mut self, inputs: &[InputArg], query: Option<&str>) -> Result<()> {
        let manifests = inputs::manifests(&self.session);
        let unnamed = inputs.iter().filter(|i| i.name.is_none()).count();
        for input in inputs {
            let location = expand_environment(&input.location)?;
            let target = inputs::target(&self.session, None, &location, &input.options)
                .map_err(|failure| misplaced(failure, query))?;
            if location.ends_with('-') {
                self.stdin_free = false;
            }
            let stem = inputs::stem(&location, &manifests);
            let name = match &input.name {
                Some(name) => name.clone(),
                None if unnamed == 1 => "it".to_string(),
                None => stem.clone(),
            };
            if self.bound.contains(&name) {
                return Err(Failure::wrong(format!(
                    "two inputs are named '{name}'; name them, as a=… b=…"
                )));
            }
            self.open_target(&name, target)?;
            self.bound.push(name.clone());
            if input.name.is_none() && unnamed == 1 {
                let source = self.session.source("it").expect("just opened");
                self.session.bind_input(source.clone());
                self.bound.retain(|b| b != "it");
                self.bound.insert(0, "it".to_string());
                if stem != "it" && !self.bound.contains(&stem) && hides_nothing(&source.ty, &stem) {
                    self.session.bind(&stem, source);
                    self.bound.push(stem);
                }
            }
        }
        Ok(())
    }

    fn bind_value(&mut self, bound: &Bound) -> Result<()> {
        let source = if bound.json {
            let text = Cursor::new(bound.text.clone().into_bytes());
            let flag = format!("--json-arg {}", bound.name);
            nql_json::package()
                .open_stream(
                    &flag,
                    text,
                    Options::new().with("infer", true),
                    &Context::none(),
                )
                .map_err(|error| Failure::wrong(error.0))?
        } else {
            let ty = primitive(&PrimitiveType::new("text"));
            Source::value(ty, Value::Text(bound.text.as_str().into()))
        };
        self.session.bind(&bound.name, source);
        self.bound.push(bound.name.clone());
        Ok(())
    }

    /// The package and options of a configured source or sink.
    pub fn place(&self, key: &str, line: u64, place: &Place) -> Result<Target> {
        let config = self.config.as_ref().expect("a configured place");
        let fail = |message: String| config.fail(line, key, message);
        let expand = |text: &str| expand_environment(text).map_err(|e| fail(e.0.into()));
        match place {
            Place::Location(location) => {
                let location = config.resolve(&expand(location)?);
                inputs::target(&self.session, None, &location, &[]).map_err(|e| fail(e.message))
            }
            Place::Options(map) => {
                let mut options = Options::new();
                let mut package = None;
                let mut location = None;
                for (name, value) in map {
                    let value = match value.as_str() {
                        Some(text) => serde_json::Value::String(expand(text)?),
                        None => value.clone(),
                    };
                    let text = value.as_str();
                    match name.as_str() {
                        "package" => package = text.map(str::to_string),
                        "location" | "path" => {
                            let resolved = config.resolve(text.unwrap_or_default());
                            location = Some(resolved.clone());
                            options = options.with(name, resolved);
                        }
                        // Beside the configuration, as paths in it are.
                        "late" => {
                            let resolved = config.resolve(text.unwrap_or_default());
                            options = options.with(name, resolved);
                        }
                        _ => options = options.with(name, value),
                    }
                }
                let package = match (package, location) {
                    (Some(package), _) => package,
                    (None, Some(location)) => {
                        inputs::target(&self.session, None, &location, &[])
                            .map_err(|e| fail(e.message))?
                            .package
                    }
                    (None, None) => {
                        return Err(fail("give a 'package', or a 'path' or 'location'".into()))
                    }
                };
                Ok(Target { package, options })
            }
        }
    }

    /// Whether the configured source `name` has a `type:` option.
    fn is_typed(&self, name: &str) -> bool {
        let entry = self.config.as_ref().and_then(|c| c.sources.get(name));
        matches!(
            entry.map(|entry| &entry.value),
            Some(Place::Options(map)) if map.keys().any(|key| key == "type")
        )
    }

    /// Whether the configured source `name` infers the type of its rows from
    /// what it holds.
    fn infers(&self, name: &str) -> bool {
        let entry = self.config.as_ref().and_then(|c| c.sources.get(name));
        let Some(entry) = entry else {
            return false;
        };
        let key = format!("sources.{name}");
        let Ok(target) = self.place(&key, entry.line, &entry.value) else {
            return false;
        };
        let options = &target.options;
        match target.package.as_str() {
            "csv" => options.get("type").is_none() && options.text("types") != Some("text"),
            "json" => options.get("infer").is_some_and(|infer| *infer != false),
            _ => false,
        }
    }

    /// Whether any configured source infers its type.
    pub fn any_infers(&self) -> bool {
        let config = self.config.as_ref();
        config.is_some_and(|c| c.sources.keys().any(|name| self.infers(name)))
    }

    /// Reads the sources that infer their types with these from now on, a
    /// source's name and its type as `saved_types` gives them; the others are
    /// inferred anew.
    pub fn remember(&mut self, types: Vec<(String, String)>) {
        let mut now = HashMap::new();
        for (name, written) in types {
            if !self.infers(&name) {
                continue;
            }
            // The option is the type of one row.
            let Ok(ty) = self.session.parse_type(&written) else {
                continue;
            };
            let row = match &ty.kind {
                Kind::List(list) => cast_target_syntax(&list.item),
                _ => written,
            };
            now.insert(name, row);
        }
        let changed = |name: &&String| self.remembered.get(*name) != now.get(*name);
        let changed: Vec<String> = self
            .remembered
            .keys()
            .chain(now.keys())
            .filter(changed)
            .cloned()
            .collect();
        for name in changed {
            self.opened.remove(&name);
        }
        self.remembered = now;
    }

    /// Opens the configured source `name`, once.
    fn open_configured(&mut self, name: &str) -> Result<()> {
        let Some(entry) = self.config.as_ref().and_then(|c| c.sources.get(name)) else {
            return Ok(());
        };
        if self.opened.contains(name) || self.bound.iter().any(|b| b == name) {
            return Ok(());
        }
        let key = format!("sources.{name}");
        let mut target = self.place(&key, entry.line, &entry.value)?;
        // What a state belongs to is what is written, not what was remembered.
        let written = target.clone();
        if let Some(ty) = self.remembered.get(name) {
            target.options.remove("infer");
            target.options.remove("types");
            target.options = target.options.with("type", ty.as_str());
        }
        let line = entry.line;
        let start = Instant::now();
        let result = self.open_target(name, target);
        self.opening += start.elapsed();
        result.map_err(|error| {
            let config = self.config.as_ref().expect("a configured source");
            config.fail(line, &key, error.message)
        })?;
        self.targets.insert(name.to_string(), written);
        self.opened.insert(name.to_string());
        Ok(())
    }

    /// Defines the named query `name`, and adds what it names to `refs`.
    fn define(&mut self, name: &str, refs: &mut Refs) -> Result<()> {
        let Some(config) = &self.config else {
            return Ok(());
        };
        let Some(entry) = config.queries.get(name) else {
            return Ok(());
        };
        if self.bound.iter().any(|b| b == name) {
            return Ok(());
        }
        let key = format!("queries.{name}");
        let ast = parse(&entry.value).map_err(|error| {
            let error = Error::of_query(error, &entry.value);
            config.fail(entry.line, &key, error.report())
        })?;
        refs.add(&ast);
        if self.defined.insert(name.to_string()) {
            self.session.define(name, &entry.value)?;
        }
        Ok(())
    }

    fn is_bound(&self, name: &str) -> bool {
        self.opened.contains(name) || self.bound.iter().any(|b| b == name)
    }

    /// Adds the configured links that `refs` may read; with `every`, all.
    fn link(&mut self, refs: &Refs, every: bool) -> Result<()> {
        let keys: Vec<String> = match &self.config {
            Some(config) => config.links.keys().cloned().collect(),
            None => return Ok(()),
        };
        // A link may lead to the records another link is from.
        loop {
            let mut changed = false;
            let mut failed = None;
            for key in &keys {
                if self.linked.contains(key) {
                    continue;
                }
                let config = self.config.as_ref().expect("links");
                let entry = &config.links[key];
                let full = format!("links.{key}");
                let Some((from, name)) = key.rsplit_once('.') else {
                    return Err(config.fail(entry.line, &full, "a link is named record.name"));
                };
                if !every && !refs.mentions(name) {
                    continue;
                }
                let root = from.split('.').next().unwrap_or(from);
                if config.sources.contains_key(root) && !self.is_bound(root) {
                    if !every {
                        continue;
                    }
                    self.open_configured(root)?;
                }
                let config = self.config.as_ref().expect("links");
                let entry = &config.links[key];
                let line = entry.line;
                let to = entry.value.to.clone();
                let one = entry.value.one;
                let on: Vec<(String, String)> = entry
                    .value
                    .on
                    .iter()
                    .map(|(a, b)| (a.clone(), b.clone()))
                    .collect();
                let replace = entry.value.replace;
                let target = to.split('.').next().unwrap_or(&to).to_string();
                self.open_configured(&target)?;
                self.query_as_source(&to)?;
                if !replace && self.session.has_link(from, name) {
                    let config = self.config.as_ref().expect("links");
                    let message = format!(
                        "{from} has a link '{name}' already; say replace: true to put this \
                         one in its place"
                    );
                    return Err(config.fail(line, &full, message));
                }
                let on: Vec<(&str, &str)> =
                    on.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                let related = match one {
                    true => self.session.relate_one(from, name, &to, &on),
                    false => self.session.relate(from, name, &to, &on),
                };
                match related {
                    Ok(()) => {
                        self.linked.insert(key.clone());
                        changed = true;
                    }
                    Err(error) => {
                        let config = self.config.as_ref().expect("links");
                        failed = Some((config.fail(line, &full, error.message), root.to_string()));
                    }
                }
            }
            if !changed {
                return match failed {
                    // Its source is not here: the query cannot read it.
                    Some((failure, root)) if every || self.is_bound(&root) => Err(failure),
                    _ => Ok(()),
                };
            }
        }
    }

    /// A link may lead to a named query: its result is then a source of its
    /// name, run when it is read.
    fn query_as_source(&mut self, name: &str) -> Result<()> {
        let Some(entry) = self.config.as_ref().and_then(|c| c.queries.get(name)) else {
            return Ok(());
        };
        let (line, text) = (entry.line, entry.value.clone());
        if self.is_bound(name) {
            return Ok(());
        }
        let key = format!("queries.{name}");
        if !self.expanding.insert(name.to_string()) {
            let config = self.config.as_ref().expect("a configured query");
            return Err(config.fail(line, &key, "a link of the query leads to the query itself"));
        }
        self.open_for(&text)?;
        let prepared = self.session.prepare(&text).map_err(|error| {
            let described = crate::report::failure(self, &text, error);
            let config = self.config.as_ref().expect("a configured query");
            config.fail(line, &key, described.message)
        })?;
        let source = Source::new(prepared.ty().clone(), Query(prepared));
        self.session.bind(name, source);
        self.bound.push(name.to_string());
        Ok(())
    }

    /// Opens what `query` names.
    pub fn open_for(&mut self, query: &str) -> Result<()> {
        // A query that does not parse is reported when it is prepared.
        let Ok(ast) = parse(query) else {
            return Ok(());
        };
        let mut refs = Refs::default();
        refs.add(&ast);
        // A `type:` option may name a type that another source brings, as a
        // database's enum: what the query names without one is opened first.
        let untyped: Vec<String> = refs
            .names
            .iter()
            .filter(|name| !self.is_typed(name))
            .cloned()
            .collect();
        for name in untyped {
            self.open_configured(&name)?;
        }
        let mut seen: HashSet<String> = HashSet::new();
        loop {
            let next = refs.names.iter().find(|n| !seen.contains(*n)).cloned();
            let Some(name) = next else {
                break;
            };
            seen.insert(name.clone());
            self.define(&name, &mut refs)?;
            self.open_configured(&name)?;
        }
        self.link(&refs, false)
    }

    /// Whether standard input may still become `it`: there is no input, and
    /// something is piped in. Nothing of it is taken.
    fn stdin_waits(&self) -> bool {
        if !self.stdin_free || self.has_inputs || std::io::stdin().is_terminal() {
            return false;
        }
        // What is looked at stays in the buffer that the input reads from.
        std::io::stdin()
            .lock()
            .fill_buf()
            .is_ok_and(|start| !start.is_empty())
    }

    fn open_stdin(&mut self) -> Result<()> {
        let start = Instant::now();
        let target = inputs::target(&self.session, None, "-", &[])?;
        self.open_target("it", target)?;
        let source = self.session.source("it").expect("just opened");
        self.session.bind_input(source);
        self.stdin_free = false;
        self.opening += start.elapsed();
        Ok(())
    }

    /// Opens every configured source and adds every link and query; what fails
    /// is given back, and the rest is there.
    pub fn open_all(&mut self) -> Vec<Failure> {
        let mut failures = Vec::new();
        let (sources, queries): (Vec<String>, Vec<String>) = match &self.config {
            Some(config) => (
                config.sources.keys().cloned().collect(),
                config.queries.keys().cloned().collect(),
            ),
            None => Default::default(),
        };
        for name in sources {
            failures.extend(self.open_configured(&name).err());
        }
        failures.extend(self.link(&Refs::default(), true).err());
        for name in queries {
            failures.extend(self.define(&name, &mut Refs::default()).err());
        }
        // With a configuration, only a query reads what is piped.
        if self.config.is_none() && self.stdin_waits() {
            failures.extend(self.open_stdin().err());
        }
        failures
    }

    /// Adds the configured links between what is bound.
    pub fn link_inputs(&mut self) -> Vec<Failure> {
        let Some(config) = &self.config else {
            return Vec::new();
        };
        // Those whose records and rows are all bound.
        let mut refs = Refs::default();
        for (key, link) in &config.links {
            let to = link.value.to.split('.').next().unwrap_or_default();
            if let Some((_, name)) = key.rsplit_once('.') {
                if self.bound.iter().any(|b| b == to) {
                    refs.steps.insert(name.to_string());
                }
            }
        }
        self.link(&refs, false).err().into_iter().collect()
    }

    /// The names the configuration has that a query may not have opened.
    pub fn configured_names(&self) -> Vec<String> {
        let Some(config) = &self.config else {
            return Vec::new();
        };
        config
            .sources
            .keys()
            .chain(config.queries.keys())
            .cloned()
            .collect()
    }

    /// Names a query, which is checked first.
    pub fn name_query(&mut self, name: &str, query: &str) -> Result<()> {
        self.prepare(query)?;
        self.session.define(name, query)?;
        if !self.bound.iter().any(|b| b == name) {
            self.bound.push(name.to_string());
        }
        Ok(())
    }

    /// Adds an input, as `name=LOCATION` or a location named by its stem.
    pub fn open_more(&mut self, text: &str) -> Result<String> {
        let input = crate::args::input(text.to_string());
        let location = expand_environment(&input.location)?;
        let target = inputs::target(&self.session, None, &location, &[])?;
        let manifests = inputs::manifests(&self.session);
        let name = input
            .name
            .unwrap_or_else(|| inputs::stem(&location, &manifests));
        let first = !self.has_inputs && self.config.is_none();
        self.open_target(&name, target)?;
        // As on the command line, the stem may not hide what is in the input.
        let source = self.session.source(&name).expect("just opened");
        if first && !hides_nothing(&source.ty, &name) {
            self.session.bind_input(source);
            self.has_inputs = true;
            return Ok("it".to_string());
        }
        self.bound.push(name.clone());
        self.has_inputs = true;
        // The first input is `it`, as on the command line.
        if first {
            let source = self.session.source(&name).expect("just opened");
            self.session.bind_input(source);
        }
        Ok(name)
    }

    pub fn has_inputs(&self) -> bool {
        self.has_inputs
    }

    pub fn has_config(&self) -> bool {
        self.config.is_some()
    }

    /// At a prompt, standard input is what is typed.
    pub fn keep_stdin(&mut self) {
        self.stdin_free = false;
    }

    /// The names a query can start with.
    pub fn names(&self) -> Vec<String> {
        let mut names = self.bound.clone();
        names.extend(self.configured_names());
        names.sort();
        names.dedup();
        names
    }

    /// The fields of the one input, which are names too.
    pub fn input_fields(&self) -> Vec<String> {
        let Some(source) = self.session.source("it") else {
            return Vec::new();
        };
        let Some(record) = source.ty.kind.as_struct() else {
            return Vec::new();
        };
        let links = record.links.iter().flat_map(|links| links.all());
        record
            .fields
            .iter()
            .map(|field| field.name.clone())
            .chain(links.map(|link| link.name.clone()))
            .collect()
    }

    pub fn prepare(&mut self, query: &str) -> Result<Prepared> {
        self.open_for(query)?;
        let mut prepared = self.session.prepare(query);
        // What is piped in is read only where the query names what nothing
        // else has, `it` at the root included.
        if let Err(error) = &prepared {
            // Looking at a pipe may wait for it, so beside a configuration
            // only a root `it` does.
            let asks = match self.config {
                None => error.message.ends_with("not in scope"),
                Some(_) => error.message == "name 'it' not in scope",
            };
            if asks && self.stdin_waits() {
                self.open_stdin()?;
                prepared = self.session.prepare(query);
            }
        }
        prepared.map_err(|error| crate::report::failure(self, query, error))
    }
}
