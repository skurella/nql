//! A session: packages, the sources and names a user gave, and running queries
//! over them.
//!
//! ```ignore
//! let mut session = Session::new().with(nql_git::package());
//! session.open_location(Some("repo"), ".", Options::new())?;
//! let prepared = session.prepare("repo.commits.{sha, n: count(changes)}")?;
//! let value = prepared.run()?;
//! ```

mod error;
mod follow;
mod identity;
mod kept;
mod keys;
mod relate;
mod schema;
mod standing;
mod status;
mod steps;
mod types;

use std::path::Path;
use std::sync::Arc;

pub use error::{Error, ErrorKind};
pub use follow::{Following, Moved, NOTHING_TO_FOLLOW};
pub use kept::{Keeping, Kept};
pub use schema::Schema;
pub use standing::{FinalRows, Grows, Keeps, Source as FollowedSource, Standing, Waits, WaitsFor};
pub use status::{saved_types, SourceStatus, Status, TableStatus};
pub use steps::Step;

use error::{session_error, start_over};
use types::{SessionTypes, TypeText};

use crate::error::ExecutionError;
use crate::exec::origin::Origin;
use crate::exec::stream::RowBatches;
use crate::exec::Executor;
use crate::optimize::{lifted_out, matches, push_down};
use crate::package::Log;
use crate::package::{
    Context, Counts, Facts, Options, Package, PackageError, Run, Source, Writer, Written,
};
use crate::plan::builder::{Builder, Built};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::format::{format_lqp_in, TypeFormatter};
use crate::plan::functions::FunctionCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::post_order;
use crate::syntax::parser::parse;
use crate::syntax::span::Span;
use crate::types::element::{Kind, PrimitiveType};
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// The name the input source has in the plan.
const INPUT: &str = "it";

pub struct Session {
    packages: Vec<Arc<dyn Package>>,
    catalog: Arc<SchemaCatalog>,
    functions: Arc<FunctionCatalog>,
    types: SessionTypes,
    pushes_down: bool,
    matches: bool,
    lifts_out: bool,
}

impl Default for Session {
    fn default() -> Session {
        Session::new()
    }
}

impl Session {
    /// The standard functions and types, and nothing to read.
    pub fn new() -> Session {
        Session {
            packages: Vec::new(),
            catalog: Arc::new(SchemaCatalog::new()),
            functions: Arc::new(crate::stdlib::function_catalog()),
            types: SessionTypes::new(),
            pushes_down: true,
            matches: true,
            lifts_out: true,
        }
    }

    /// Adds a package, its types and its functions.
    ///
    /// # Panics
    /// Where one of its functions has a name that is taken: see `try_with`.
    pub fn with(self, package: impl Package + 'static) -> Session {
        match self.try_with(package) {
            Ok(session) => session,
            Err(error) => panic!("{error}"),
        }
    }

    pub fn try_with(mut self, package: impl Package + 'static) -> Result<Session, Error> {
        for function in package.functions() {
            if self.functions.function(&function.name).is_some() {
                return Err(session_error(format!(
                    "package '{}' adds the function '{}', which there is already",
                    package.manifest().name,
                    function.name
                )));
            }
            Arc::make_mut(&mut self.functions).insert(Arc::new(function));
        }
        let package: Arc<dyn Package> = Arc::new(package);
        self.types.add_package(package.clone());
        self.packages.push(package);
        Ok(self)
    }

    /// Whether `ty` is a type only a source that has it makes known, as a
    /// database's enum is: its package does not declare it, nor read it from
    /// its text.
    pub fn is_of_a_source(&self, ty: &PrimitiveType) -> bool {
        !self.types.declares(ty)
    }

    /// Plans are run as built, with nothing pushed to readers.
    pub fn without_pushdown(mut self) -> Session {
        self.pushes_down = false;
        self
    }

    /// Filters by equality over a list repeated for each row are run as
    /// filters, not as matches.
    pub fn without_matches(mut self) -> Session {
        self.matches = false;
        self
    }

    /// What does not depend on a row is computed for each row, as written.
    pub fn without_lifting_out(mut self) -> Session {
        self.lifts_out = false;
        self
    }

    pub fn packages(&self) -> &[Arc<dyn Package>] {
        &self.packages
    }

    /// The functions a query can call.
    pub fn functions(&self) -> &FunctionCatalog {
        &self.functions
    }

    fn catalog_mut(&mut self) -> &mut SchemaCatalog {
        Arc::make_mut(&mut self.catalog)
    }

    /// Opens a source of the package `package_name` as `name`.
    pub fn open(&mut self, name: &str, package_name: &str, options: Options) -> Result<(), Error> {
        let package = self
            .packages
            .iter()
            .find(|p| p.manifest().name == package_name)
            .ok_or_else(|| session_error(format!("no package {package_name:?}")))?;
        let source = self.open_source(name, package.as_ref(), options)?;
        self.bind(name, source);
        Ok(())
    }

    fn open_source(
        &self,
        name: &str,
        package: &dyn Package,
        mut options: Options,
    ) -> Result<Source, Error> {
        let parse_type = |text: &str| {
            self.parse_type(text)
                .map_err(|error| PackageError::new(error.message))
        };
        let facts = Facts::take(&mut options)?;
        let source = package.open(options, &Context::new(&parse_type).named(name))?;
        Ok(facts.apply(source)?)
    }

    /// What each source with facts has set aside so far, by its name: rows
    /// late, ahead of the clock, without an event time, or copies.
    pub fn set_aside(&self) -> Vec<(String, Counts)> {
        set_aside(&self.catalog)
    }

    /// The source bound as `name`.
    pub fn source(&self, name: &str) -> Option<Source> {
        self.catalog.get_source(name).cloned()
    }

    /// The package for `location`: by its scheme, then its extension, then
    /// what a package recognizes.
    pub fn package_of(&self, location: &str) -> Result<String, Error> {
        let scheme = location.split_once(':').map(|(scheme, _)| scheme);
        // An extension may have two parts, as `json.gz`.
        let file = Path::new(location)
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let manifests: Vec<_> = self.packages.iter().map(|p| p.manifest()).collect();
        let by_scheme = manifests
            .iter()
            .find(|m| scheme.is_some_and(|s| m.schemes.iter().any(|other| other == s)));
        let by_extension = || {
            manifests.iter().find(|m| {
                m.extensions.iter().any(|extension| {
                    let stem = file.strip_suffix(&extension.to_ascii_lowercase());
                    stem.is_some_and(|stem| stem.ends_with('.'))
                })
            })
        };
        let recognized = || {
            let package = self.packages.iter().find(|p| p.recognizes(location))?;
            Some(package.manifest().name)
        };
        by_scheme
            .or_else(by_extension)
            .map(|m| m.name.clone())
            .or_else(recognized)
            .ok_or_else(|| {
                let shown = crate::package::redact(location);
                session_error(format!("no package opens {shown:?}"))
            })
    }

    /// Opens `location` as `name`, or without one as the input.
    pub fn open_location(
        &mut self,
        name: Option<&str>,
        location: &str,
        extra: Options,
    ) -> Result<(), Error> {
        let package = self.package_of(location)?;
        let package = self
            .packages
            .iter()
            .find(|p| p.manifest().name == package)
            .expect("a package found by its location");
        let mut options = extra;
        options = options.with("location", location);
        let source = self.open_source(name.unwrap_or("it"), package.as_ref(), options)?;
        match name {
            Some(name) => self.bind(name, source),
            None => self.bind_input(source),
        }
        Ok(())
    }

    pub fn bind(&mut self, name: &str, source: impl Into<Source>) {
        let source = source.into();
        self.types.add_source(name, &source.ty);
        self.catalog_mut().register_source(name, source);
    }

    /// Makes `source` the input: `it`, and where it is one struct, its fields
    /// and links as names too.
    pub fn bind_input(&mut self, source: impl Into<Source>) {
        self.bind(INPUT, source);
        self.catalog_mut().set_input(INPUT);
    }

    /// The input, if one is bound.
    pub fn input(&self) -> Option<Input<'_>> {
        let name = self.catalog.input()?;
        let ty = self.catalog.get_type(name).expect("the input is a source");
        let mut names = Vec::new();
        if let (Kind::Struct(record), false) = (&ty.kind, ty.optional) {
            let fields = record.fields.iter();
            names.extend(fields.map(|field| (field.name.clone(), field.ty.clone())));
            for link in record.links.iter().flat_map(|links| links.all()) {
                if record.link(&link.name).is_some() {
                    names.push((link.name.clone(), link.ty.clone()));
                }
            }
        }
        Some(Input { name, ty, names })
    }

    /// Names a query: naming `name` is naming what it gives.
    pub fn define(&mut self, name: &str, query_text: &str) -> Result<(), Error> {
        let query = parse(query_text).map_err(|e| Error::of_query(e, query_text))?;
        self.catalog_mut().register_query(name, query);
        Ok(())
    }

    /// Gives a primitive type a bare name.
    pub fn name_type(&mut self, name: &str, ty: PrimitiveType) {
        self.types.add_alias(name, ty);
    }

    /// Adds the link `name` to the records `from` names, as `shop.orders` or
    /// `repo.commit`: the rows of `to` whose fields equal theirs, `on` pairing
    /// `(own field, field of to)`.
    pub fn relate(
        &mut self,
        from: &str,
        name: &str,
        to: &str,
        on: &[(&str, &str)],
    ) -> Result<(), Error> {
        relate::relate(self.catalog_mut(), from, name, to, on, false)
    }

    /// `relate` for a link to one row: the first that matches, or null.
    pub fn relate_one(
        &mut self,
        from: &str,
        name: &str,
        to: &str,
        on: &[(&str, &str)],
    ) -> Result<(), Error> {
        relate::relate(self.catalog_mut(), from, name, to, on, true)
    }

    /// Whether the records `from` names have a link called `name`.
    pub fn has_link(&mut self, from: &str, name: &str) -> bool {
        relate::has_link(self.catalog_mut(), from, name)
    }

    /// A type written as text: `list(postgres.numeric(10,2))?`.
    pub fn parse_type(&self, text: &str) -> Result<NqlType, Error> {
        TypeText {
            text,
            rest: text,
            types: &self.types,
        }
        .whole()
    }

    fn build(&self, query: &str) -> Result<Built, Error> {
        let error = |e| Error::of_query(e, query);
        let ast = parse(query).map_err(error)?;
        Builder::new(&self.catalog, &self.functions, &self.types)
            .build(&ast)
            .map_err(error)
    }

    /// Parses, types and plans `query`.
    pub fn prepare(&self, query: &str) -> Result<Prepared, Error> {
        let mut built = self.build(query)?;
        // A view is made from the plan as built.
        let as_built = (built.plan.clone(), built.root);
        let ids = 0..built.plan.len();
        let as_built_spans = ids.map(|id| built.source_span(NodeId(id as u32))).collect();
        // Work that no row changes is done once, first, so that an aggregate
        // over a whole source may then be pushed to it.
        if self.lifts_out {
            built.rewrite(lifted_out(&built.plan, built.root));
        }
        if self.pushes_down {
            push_down(&mut built.plan, built.root, &self.catalog);
        }
        if self.matches {
            built.rewrite(matches(&built.plan, built.root));
        }
        Ok(Prepared {
            catalog: self.catalog.clone(),
            built,
            as_built,
            query: query.to_string(),
            as_built_spans,
        })
    }

    /// Each root name with its type.
    pub fn schema(&self) -> Schema {
        let sources = self.catalog.names().iter().map(|name| {
            let ty = self.catalog.get_type(name).expect("a source's name");
            (name.clone(), Ok(ty.clone()))
        });
        let queries = self.catalog.query_names().into_iter().map(|name| {
            let ty = self
                .build(name)
                .map(|built| built.plan.ty(built.root).clone())
                .map_err(|error| error.message);
            (name.to_string(), ty)
        });
        Schema {
            roots: sources.chain(queries).collect(),
        }
    }
}

fn set_aside(catalog: &SchemaCatalog) -> Vec<(String, Counts)> {
    let names = catalog.names().iter();
    names
        .filter_map(|name| {
            let aside = catalog.get_source(name)?.reader.aside()?;
            Some((name.clone(), aside.counts()))
        })
        .collect()
}

/// The source a session's queries read as `it`.
#[derive(Debug)]
pub struct Input<'a> {
    /// What it is called in the plan.
    pub name: &'a str,
    pub ty: &'a NqlType,
    /// Where it is one struct, the names it adds: its fields, then its links,
    /// each with its type.
    pub names: Vec<(String, NqlType)>,
}

/// A query that is typed and planned, over the sources as they were.
pub struct Prepared {
    catalog: Arc<SchemaCatalog>,
    built: Built,
    /// The plan before any rewrite, and its root: what `follow` keeps current.
    as_built: (Plan, NodeId),
    /// The query as it was written.
    query: String,
    /// Where the query wrote each node of that plan.
    as_built_spans: Vec<Option<Span>>,
}

impl Prepared {
    /// The logs of the sources that change, each once.
    pub fn logs(&self) -> Vec<Arc<dyn Log>> {
        let mut logs: Vec<Arc<dyn Log>> = Vec::new();
        let (plan, root) = &self.as_built;
        for node in post_order(plan, *root) {
            let reader = match plan.kind(node) {
                NodeKind::Scan { key, .. } => self.catalog.get_source(key).map(|s| &s.reader),
                NodeKind::Link { link, .. } => Some(&link.reader),
                _ => None,
            };
            let Some(feed) = reader.and_then(|reader| reader.feed()) else {
                continue;
            };
            let known =
                |log: &Arc<dyn Log>| std::ptr::addr_eq(Arc::as_ptr(log), Arc::as_ptr(&feed.log));
            if !logs.iter().any(known) {
                logs.push(feed.log);
            }
        }
        logs
    }

    /// `error`, at the place in the query that made it, and in its row.
    fn placed(&self, error: ExecutionError, origin: Option<Origin>, unreadable: bool) -> Error {
        let mut placed = Error::from(error);
        if unreadable {
            placed.kind = ErrorKind::Package;
        }
        let Some(origin) = origin else {
            return placed;
        };
        if let Some(span) = self.built.source_span(origin.node) {
            placed.span = Some(span);
            placed.source = Some(self.query.clone());
        }
        placed.note = origin.row.map(|row| format!("in row [{row}]").into());
        placed
    }
    pub fn ty(&self) -> &NqlType {
        self.built.plan.ty(self.built.root)
    }

    /// Where the query wrote the field `path`, as `total` or `item.price`, of
    /// its result's rows: the expression that gives it.
    pub fn field_span(&self, path: &str) -> Option<Span> {
        let mut node = self.built.root;
        for name in path.split('.') {
            node = field_of(&self.built.plan, node, name)?;
        }
        self.built.source_span(node)
    }

    /// The plan in short: what is read, and what is left to do in memory.
    pub fn steps(&self) -> Vec<Step> {
        steps::steps(
            &self.built.plan,
            self.built.root,
            &self.catalog,
            |node| self.built.source_span(node),
            |node| self.built.equalities(node).to_vec(),
        )
    }

    /// The plan, with what each read asks of its reader: the file, the SQL.
    pub fn explain(&self) -> String {
        format_lqp_in(
            &self.built.plan,
            self.built.root,
            &mut TypeFormatter::new(),
            Some(&self.catalog),
        )
    }

    /// `Session::set_aside`, over the sources this query was planned on.
    pub fn set_aside(&self) -> Vec<(String, Counts)> {
        set_aside(&self.catalog)
    }

    fn executor(&self, run: Run) -> Executor<'_> {
        Executor::new(&self.catalog).in_run(run)
    }

    /// Whether `batches` holds one batch at a time.
    pub fn streams(&self) -> bool {
        self.batches().streams()
    }

    pub fn run(&self) -> Result<Value, Error> {
        self.run_in(Run::new())
    }

    /// `run` as part of `run`, which may be cancelled.
    pub fn run_in(&self, run: Run) -> Result<Value, Error> {
        // Where a slice needs only the start of a source, only that is read.
        let mut batches = self.batches_in(run.clone());
        // Batches have no rows both for a list that is empty and for one that
        // is null, so a list that may be null is run whole.
        let is_list = matches!(self.ty().kind, Kind::List(_));
        if batches.rows().stops_early() && !(is_list && self.ty().optional) {
            let mut rows = Vec::new();
            for batch in &mut batches {
                rows.extend(batch?);
            }
            return Ok(match is_list {
                true => Value::List(rows),
                false => rows.pop().expect("one value"),
            });
        }
        let executor = self.executor(run.clone());
        let value = executor.execute(&self.built.plan, self.built.root);
        let value =
            value.map_err(|error| self.placed(error, executor.origin(), executor.unreadable()));
        run.end();
        value
    }

    /// The result's rows batch by batch: the root's rows where it is a list,
    /// otherwise its one value. Ends after an error.
    pub fn batches(&self) -> Batched<'_> {
        self.batches_in(Run::new())
    }

    pub fn batches_in(&self, run: Run) -> Batched<'_> {
        let rows = RowBatches::new(
            self.executor(run.clone()),
            &self.built.plan,
            self.built.root,
        );
        Batched {
            rows: Some(rows),
            run,
            prepared: self,
        }
    }

    /// Writes the result. The writer is told the type before anything runs,
    /// and aborted where the query or the writing fails.
    pub fn write_to(&self, writer: &mut dyn Writer) -> Result<Written, Error> {
        self.write_in(writer, Run::new())
    }

    /// `write_to` as part of `run`, which may be cancelled.
    pub fn write_in(&self, writer: &mut dyn Writer, run: Run) -> Result<Written, Error> {
        writer.begin(self.ty())?;
        let written = self.write_batches(writer, run);
        if written.is_err() {
            writer.abort();
        }
        written
    }

    fn write_batches(&self, writer: &mut dyn Writer, run: Run) -> Result<Written, Error> {
        // Batches have no rows both for a list that is empty and for one that
        // is null, so a list that may be null is run whole.
        if matches!(self.ty().kind, Kind::List(_)) && self.ty().optional {
            match self.run_in(run)? {
                Value::Null => {
                    writer.null()?;
                }
                Value::List(rows) if rows.is_empty() => {}
                Value::List(rows) => writer.write(rows)?,
                other => unreachable!("a list is {other:?}"),
            }
        } else {
            for rows in self.batches_in(run) {
                writer.write(rows?)?;
            }
        }
        Ok(writer.finish()?)
    }
}

/// The node that gives the field `name` of the rows `node` gives, where the
/// plan shows it.
fn field_of(plan: &Plan, node: NodeId, name: &str) -> Option<NodeId> {
    match plan.kind(node) {
        NodeKind::Struct { fields } => {
            let found = fields.iter().find(|(field, _)| field == name);
            found.map(|(_, value)| *value)
        }
        NodeKind::Projection { value, .. } => field_of(plan, *value, name),
        NodeKind::Filter { input, .. } => field_of(plan, *input, name),
        NodeKind::Lift { producer, .. } => field_of(plan, *producer, name),
        NodeKind::Match { target, .. } => field_of(plan, *target, name),
        _ => None,
    }
}

/// The batches of a run, which ends when this is dropped.
pub struct Batched<'a> {
    rows: Option<RowBatches<'a>>,
    run: Run,
    prepared: &'a Prepared,
}

impl<'a> Batched<'a> {
    fn rows(&self) -> &RowBatches<'a> {
        self.rows.as_ref().expect("held until dropped")
    }

    /// Whether the plan runs batch by batch, holding one at a time.
    pub fn streams(&self) -> bool {
        self.rows().streams()
    }
}

impl Iterator for Batched<'_> {
    type Item = Result<Vec<Value>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let rows = self.rows.as_mut().expect("held until dropped");
        let next = rows.next()?;
        Some(next.map_err(|error| {
            let prepared = self.prepared;
            prepared.placed(error, rows.origin(), rows.unreadable())
        }))
    }
}

impl Drop for Batched<'_> {
    fn drop(&mut self) {
        // What holds the run's state goes first.
        self.rows = None;
        self.run.end();
    }
}
