//! Reading a file: its schema, its values and what is pushed to it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use nql::package::prelude::*;
use nql::package::BATCH_ROWS;
use nql::types::decimal::Decimal;
use nql::types::time::{parse_date, Timestamp};
use nql::types::value::format_float;
use nql_sql::{
    json_value, quote, Column, Connection, Dialect, ForeignKey, Parameter, Rows, Schema, SqlColumn,
    SqlKind, Statement, Table,
};
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, OpenFlags};

use crate::functions::{error, extreme, register};
use crate::types::{declared_precision, declared_scale, scaled_numeric, ColumnType};

pub fn open(path: &Path) -> Result<Source> {
    let doing = |e: rusqlite::Error| PackageError::new(format!("opening {}: {e}", path.display()));
    let connection = read_only(path).map_err(doing)?;
    let utf8 = pragma(&connection, "encoding").map_err(doing)? == "UTF-8";
    // In WAL mode a long read transaction blocks no writer.
    let snapshots = pragma(&connection, "journal_mode").map_err(doing)? == "wal";
    let schema = schema(&connection, utf8).map_err(doing)?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("database");
    let (shared, idle) = match snapshots {
        true => (None, vec![connection]),
        false => (Some(Mutex::new(connection)), Vec::new()),
    };
    let database = Sqlite {
        shared,
        idle: Arc::new(Mutex::new(idle)),
        path: path.to_path_buf(),
    };
    Ok(nql_sql::database(name, schema, database))
}

fn pragma(connection: &rusqlite::Connection, name: &str) -> rusqlite::Result<String> {
    connection.query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
}

struct Info {
    name: String,
    view: bool,
    without_rowid: bool,
    strict: bool,
}

fn schema(connection: &rusqlite::Connection, utf8: bool) -> rusqlite::Result<Schema> {
    let mut statement = connection.prepare(
        "SELECT name, type, wr, strict FROM pragma_table_list \
         WHERE schema = 'main' AND type IN ('table', 'view', 'virtual') \
         AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
    )?;
    let infos = statement
        .query_map([], |row| {
            Ok(Info {
                name: row.get(0)?,
                view: row.get::<_, String>(1)? == "view",
                without_rowid: row.get(2)?,
                strict: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let unsure = compound_views(connection)?;
    let mut tables = Vec::new();
    for info in &infos {
        // A view of a table that is gone, or a virtual table of a module that
        // is not there, is left out.
        let select = format!("SELECT * FROM {}", quote(&info.name));
        if info.view && connection.prepare(&select).is_err() {
            continue;
        }
        let uncertain = unsure.contains(&info.name.to_lowercase());
        match table(connection, info, utf8, uncertain) {
            Ok(table) => tables.push(table),
            Err(_) if info.view => continue,
            Err(error) => return Err(error),
        }
    }
    // A foreign key names its table in any case, and may leave out the
    // columns, meaning the primary key.
    let names: Vec<(String, Vec<String>)> = tables
        .iter()
        .map(|t| (t.name.clone(), t.primary_key.clone()))
        .collect();
    for table in &mut tables {
        for key in &mut table.foreign_keys {
            let found = names.iter().find(|n| n.0.eq_ignore_ascii_case(&key.table));
            if let Some((name, primary_key)) = found {
                key.table = name.clone();
                if key.referenced.is_empty() {
                    key.referenced = primary_key.clone();
                }
            }
        }
    }
    for table in 0..tables.len() {
        for key in 0..tables[table].foreign_keys.len() {
            let foreign = &tables[table].foreign_keys[key];
            let Some(to) = tables.iter().find(|t| t.name == foreign.table) else {
                continue;
            };
            let referenced: Vec<String> = foreign
                .referenced
                .iter()
                .map(|wanted| {
                    let column = to
                        .columns
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(wanted));
                    column.map_or_else(|| wanted.clone(), |c| c.name.clone())
                })
                .collect();
            tables[table].foreign_keys[key].referenced = referenced;
        }
    }
    Ok(Schema { tables })
}

fn table(
    connection: &rusqlite::Connection,
    info: &Info,
    utf8: bool,
    uncertain: bool,
) -> rusqlite::Result<Table> {
    let mut statement = connection.prepare(
        "SELECT name, type, \"notnull\", pk FROM pragma_table_xinfo(?1) \
         WHERE hidden <> 1 ORDER BY cid",
    )?;
    let rows = statement
        .query_map([&info.name], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut keyed: Vec<(i64, String)> = rows
        .iter()
        .filter(|r| r.3 > 0)
        .map(|r| (r.3, r.0.clone()))
        .collect();
    keyed.sort();
    let primary_key: Vec<String> = keyed.into_iter().map(|k| k.1).collect();
    // `INTEGER PRIMARY KEY` is the rowid, which holds nothing but integers;
    // every other primary key has an index of its own.
    let has_index: bool = connection.query_row(
        "SELECT count(*) > 0 FROM pragma_index_list(?1) WHERE origin = 'pk'",
        [&info.name],
        |row| row.get(0),
    )?;
    // The primary key, and the rowid: the order where there is no key, and
    // between the rows whose key is null, which SQLite allows.
    let row_order = (!info.view).then(|| {
        // Texts by code point, as NQL orders them, whatever their collation.
        let term = |name: &String| {
            let declared = &rows.iter().find(|r| r.0 == *name).expect("a column").1;
            match ColumnType::of_declared(declared) {
                ColumnType::Text | ColumnType::Label | ColumnType::Any => {
                    format!("{} COLLATE BINARY", quote(name))
                }
                _ => quote(name),
            }
        };
        let mut terms: Vec<String> = primary_key.iter().map(term).collect();
        if !info.without_rowid {
            let taken = |alias: &str| rows.iter().any(|r| r.0.eq_ignore_ascii_case(alias));
            let alias = ["_rowid_", "rowid", "oid"].into_iter().find(|a| !taken(a));
            terms.extend(alias.map(str::to_string));
        }
        terms
    });
    let columns = rows
        .into_iter()
        .map(|(name, declared, not_null, pk)| {
            let ty = match uncertain {
                true => ColumnType::Any,
                false => ColumnType::of_declared(&declared),
            };
            let rowid = pk > 0
                && primary_key.len() == 1
                && !info.without_rowid
                && !has_index
                && declared.eq_ignore_ascii_case("INTEGER");
            let nullable = info.view || !(not_null || rowid);
            let scale = (ty == ColumnType::Numeric)
                .then(|| declared_precision(&declared).zip(declared_scale(&declared)))
                .flatten();
            let mut nql = match scale {
                Some((precision, scale)) => primitive(&scaled_numeric(precision, scale)),
                None => primitive(&ty.primitive()),
            };
            // JSON's own null is a null.
            if nullable || ty == ColumnType::Json {
                nql = optional(nql);
            }
            // A STRICT table holds only its declared types, of which these
            // names are.
            let typed = rowid || info.strict;
            Column {
                name,
                ty: nql,
                sql: column(ty, typed, info.view, utf8),
            }
        })
        .collect();
    let mut statement = connection.prepare(
        "SELECT id, \"table\", \"from\", \"to\" FROM pragma_foreign_key_list(?1) ORDER BY id, seq",
    )?;
    let mut rows = statement.query([&info.name])?;
    let mut foreign_keys: Vec<(i64, ForeignKey)> = Vec::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if foreign_keys.last().is_none_or(|k| k.0 != id) {
            let key = ForeignKey {
                columns: Vec::new(),
                table: row.get(1)?,
                referenced: Vec::new(),
            };
            foreign_keys.push((id, key));
        }
        let key = &mut foreign_keys.last_mut().expect("just pushed").1;
        key.columns.push(row.get(2)?);
        if let Some(to) = row.get::<_, Option<String>>(3)? {
            key.referenced.push(to);
        }
    }
    // SQLite numbers them from the last declared.
    foreign_keys.reverse();
    Ok(Table {
        namespace: None,
        name: info.name.clone(),
        view: info.view,
        columns,
        primary_key,
        row_order,
        foreign_keys: foreign_keys.into_iter().map(|k| k.1).collect(),
    })
}

/// The views, in small letters, whose columns may hold what their declared
/// types do not say: SQLite types a column of a `UNION` by one of its sides.
/// A view of such a view is one.
fn compound_views(connection: &rusqlite::Connection) -> rusqlite::Result<HashSet<String>> {
    let mut statement =
        connection.prepare("SELECT name, sql FROM sqlite_schema WHERE type = 'view'")?;
    let views = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // The words of each view's text; one in a string makes it unsure too.
    let views: Vec<(String, HashSet<String>)> = views
        .into_iter()
        .map(|(name, sql)| {
            let words = sql.split(|c: char| !(c.is_alphanumeric() || c == '_'));
            (name.to_lowercase(), words.map(str::to_lowercase).collect())
        })
        .collect();
    let compound = ["union", "intersect", "except"];
    let mut unsure: HashSet<String> = HashSet::new();
    loop {
        let found = views.iter().find(|(name, words)| {
            let mixes = compound.iter().any(|w| words.contains(*w));
            let reads_one = words.iter().any(|w| unsure.contains(w));
            !unsure.contains(name) && (mixes || reads_one)
        });
        let Some((name, _)) = found else {
            return Ok(unsure);
        };
        unsure.insert(name.clone());
    }
}

/// What is pushed for a column of `ty`. Where the table does not hold the
/// column to its type, a value of another kind is found in the query itself:
/// a check when the file is opened would not hold for later writes.
fn column(ty: ColumnType, typed: bool, view: bool, utf8: bool) -> SqlColumn {
    use ColumnType as T;
    let mut sql = match ty {
        T::Integer => SqlColumn::plain(
            SqlKind::Int {
                min: i64::MIN,
                max: i64::MAX,
            },
            "INTEGER",
        ),
        T::Boolean => SqlColumn::plain(SqlKind::Bool, "INTEGER"),
        T::Real => SqlColumn::plain(SqlKind::Float, "REAL"),
        T::Numeric => SqlColumn::plain(
            SqlKind::Decimal {
                precision: Some(38),
            },
            "NUMERIC",
        ),
        T::Blob => SqlColumn::plain(SqlKind::Bytes, "BLOB"),
        T::Text | T::Label | T::Time => SqlColumn::plain(SqlKind::Text, "TEXT"),
        T::Date => SqlColumn::plain(SqlKind::Date, "TEXT"),
        T::Datetime => SqlColumn::plain(SqlKind::Timestamp { zoned: false }, "TEXT"),
        T::Json | T::Any => {
            let mut sql = SqlColumn::read_only();
            // JSON's `null` is a null and not `NULL` in SQL.
            sql.null_test = ty == T::Any;
            sql.wrong = Some(wrong(ty));
            return sql;
        }
    };
    if matches!(sql.kind, SqlKind::Text) {
        // The column may declare another collation.
        let operand = "{} COLLATE BINARY";
        sql.equality = Some(operand.to_string());
        // BINARY compares bytes, which in UTF-16 is not by code point.
        sql.order = utf8.then(|| operand.to_string());
        sql.key = Some((operand.to_string(), "TEXT".to_string()));
    }
    // NUMERIC affinity would turn a text such as '2024' into a number; `+`
    // takes the affinity away. Texts of a date are in time order, and those of
    // a time once `T` and the space are one.
    let operand = match ty {
        T::Date | T::Label | T::Time => Some("+{} COLLATE BINARY"),
        T::Datetime => Some("replace({}, 'T', ' ') COLLATE BINARY"),
        _ => None,
    };
    if let Some(operand) = operand {
        sql.equality = Some(operand.to_string());
        // Only the texts of a date or a time are all ASCII, which UTF-16's
        // bytes order as code points do.
        let ascii = matches!(ty, T::Date | T::Datetime);
        sql.order = (utf8 || ascii).then(|| operand.to_string());
    }
    // A float key is not equal to itself as NQL has it; a date's affinity
    // would match keys that its values do not equal.
    if view || matches!(ty, T::Real | T::Date | T::Datetime | T::Label | T::Time) {
        sql.key = None;
    }
    // A STRICT table still holds a text that is not UTF-8.
    if !typed || ty == T::Text {
        sql.wrong = Some(wrong(ty));
    }
    sql.differs = differs(ty).map(str::to_string);
    sql.extreme = extreme(ty).map(str::to_string);
    sql
}

/// True of the stored values that `value` reads as errors.
fn wrong(ty: ColumnType) -> String {
    format!("{}({{}})", error(ty))
}

/// True of values that `value` reads and SQL compares otherwise.
fn differs(ty: ColumnType) -> Option<&'static str> {
    match ty {
        // A fraction, `Z` or an offset, or a date alone: not the form whose
        // texts are in time order.
        ColumnType::Datetime => Some("datetime({}) IS NOT replace({}, 'T', ' ')"),
        _ => None,
    }
}

/// A stored value as its column's type holds it.
pub(crate) fn value(value: ValueRef<'_>, ty: &PrimitiveType) -> Value {
    let held = match (ty.domain(), value) {
        (_, ValueRef::Null) => Some(Value::Null),
        (Domain::Bool, ValueRef::Integer(n @ (0 | 1))) => Some(Value::Bool(n == 1)),
        (Domain::Integer { min, max }, ValueRef::Integer(n)) => {
            (*min..=*max).contains(&n.into()).then_some(Value::Int(n))
        }
        (Domain::Float { .. }, ValueRef::Real(x)) => Some(Value::Float(x)),
        (Domain::Float { .. }, ValueRef::Integer(n)) => {
            (n as f64 as i128 == i128::from(n)).then_some(Value::Float(n as f64))
        }
        (Domain::Text { .. }, ValueRef::Text(text)) => utf8(text).map(|t| Value::Text(t.into())),
        // `YYYY-MM-DD`, and nothing else.
        (Domain::Date, ValueRef::Text(text)) => utf8(text)
            .filter(|t| t.len() == 10 && !t.starts_with(['-', '+']))
            .and_then(parse_date)
            .map(Value::Date),
        (Domain::Timestamp { .. }, ValueRef::Text(text)) => utf8(text)
            .and_then(Timestamp::parse)
            .map(|(t, _)| Value::Timestamp(t)),
        (Domain::Bytes { .. }, ValueRef::Blob(bytes)) => Some(Value::Bytes(bytes.into())),
        (Domain::Decimal { .. }, ValueRef::Integer(n)) => Some(at_scale(n.into(), ty)),
        (Domain::Decimal { .. }, ValueRef::Real(x)) => {
            Decimal::from_f64(x).map(|d| at_scale(d, ty))
        }
        // The standard `dynamic` is a JSON column's; `sqlite.any` is not.
        (Domain::Dynamic, ValueRef::Text(text)) if ty.package().is_none() => json_value(text).ok(),
        (Domain::Dynamic, ValueRef::Blob(_)) if ty.package().is_none() => None,
        (Domain::Dynamic, ValueRef::Integer(n)) => Some(Value::Int(n)),
        (Domain::Dynamic, ValueRef::Real(x)) => Some(Value::Float(x)),
        (Domain::Dynamic, ValueRef::Text(text)) => utf8(text).map(|t| Value::Text(t.into())),
        (Domain::Dynamic, ValueRef::Blob(bytes)) => Some(Value::Bytes(bytes.into())),
        _ => None,
    };
    held.unwrap_or_else(|| {
        let found = match value {
            ValueRef::Null => "a null".to_string(),
            ValueRef::Integer(n) => n.to_string(),
            ValueRef::Real(x) => format_float(x),
            ValueRef::Text(text) => match utf8(text) {
                Some(text) => {
                    let start: String = text.chars().take(40).collect();
                    format!("'{start}'")
                }
                None => "a text that is not UTF-8".to_string(),
            },
            ValueRef::Blob(bytes) => format!("a blob of {} bytes", bytes.len()),
        };
        // The column's name is put before this by the reader.
        let wanted = match ty.domain() {
            Domain::Dynamic => "JSON".to_string(),
            _ => match ty.name() {
                "integer" => "an integer".to_string(),
                name => format!("a {name}"),
            },
        };
        Value::Error(format!("{found} is not {wanted}").into())
    })
}

/// `number` at the scale its column declares, where it has no more digits.
fn at_scale(number: Decimal, ty: &PrimitiveType) -> Value {
    let declared = declared_scale(ty.name());
    let shown = declared.and_then(|scale| number.rescale(scale));
    Value::Decimal(shown.unwrap_or(number))
}

fn utf8(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok()
}

struct Sqlite {
    /// The connection all reads take turns at; None in WAL mode, where each
    /// run has its own.
    shared: Option<Mutex<rusqlite::Connection>>,
    /// In WAL mode, the connections no run is reading with.
    idle: Arc<Mutex<Vec<rusqlite::Connection>>>,
    path: PathBuf,
}

/// A run's connection, in the read transaction that all its reads see one
/// snapshot by. It ends with the run.
struct Snapshot {
    /// None only as it is dropped.
    connection: Mutex<Option<rusqlite::Connection>>,
    idle: Arc<Mutex<Vec<rusqlite::Connection>>>,
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // A poisoned lock: a panic is already on its way.
        let (Ok(mut connection), Ok(mut idle)) = (self.connection.lock(), self.idle.lock()) else {
            return;
        };
        // Where this fails the connection is closed, which ends its snapshot.
        if let Some(connection) = connection.take() {
            if connection.execute_batch("COMMIT").is_ok() {
                idle.push(connection);
            }
        }
    }
}

impl Sqlite {
    fn snapshot(&self, run: &Run) -> Result<Arc<Snapshot>> {
        let error = |e: rusqlite::Error| PackageError::new(e.to_string());
        let key = format!("sqlite:{:p}", Arc::as_ptr(&self.idle));
        run.state(&key, || {
            let idle = self.idle.lock().expect("the connections").pop();
            let connection = match idle {
                Some(connection) => connection,
                None => read_only(&self.path).map_err(error)?,
            };
            connection.execute_batch("BEGIN").map_err(error)?;
            Ok(Snapshot {
                connection: Mutex::new(Some(connection)),
                idle: self.idle.clone(),
            })
        })
    }
}

impl Connection for Sqlite {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn fetch(&self, statement: &Statement, run: &Run) -> Result<Vec<Vec<Value>>> {
        let mut rows = Vec::new();
        let take = |row| {
            rows.push(row);
            Ok(())
        };
        match &self.shared {
            Some(shared) => {
                let connection = shared.lock().expect("the connection");
                step(&connection, statement, run, take)?;
            }
            None => {
                let snapshot = self.snapshot(run)?;
                let connection = snapshot.connection.lock().expect("the connection");
                let connection = connection.as_ref().expect("held until dropped");
                step(connection, statement, run, take)?;
            }
        }
        Ok(rows)
    }

    /// Steps through the rows on a thread with a connection of its own, which
    /// holds its read lock until the last row, so that nothing is written in
    /// between. In WAL mode a writer does not wait for that lock, and only the
    /// run's one transaction gives one snapshot: the rows are read at once.
    fn stream(&self, statement: Statement, run: &Run) -> Result<Rows> {
        if self.shared.is_none() {
            let mut rows = self.fetch(&statement, run)?.into_iter();
            return Ok(Box::new(std::iter::from_fn(move || {
                let chunk: Vec<Vec<Value>> = rows.by_ref().take(BATCH_ROWS).collect();
                (!chunk.is_empty()).then_some(Ok(chunk))
            })));
        }
        Ok(Box::new(Stream::start(&self.path, statement, run)?))
    }
}

/// The rows of a statement, from a thread that steps through them with a
/// connection of its own. Ending or dropping this returns only when the thread
/// is gone, and with it the connection's lock on the file: whoever reads on may
/// write the file next.
struct Stream {
    /// None once the thread has been let go.
    reading: Option<(Receiver<Message>, JoinHandle<()>)>,
    /// Stops a statement that is between rows, as one that filters is for long.
    stop: Arc<AtomicBool>,
}

impl Stream {
    fn start(path: &Path, statement: Statement, run: &Run) -> Result<Stream> {
        let error = |e: rusqlite::Error| PackageError::new(e.to_string());
        let connection = read_only(path).map_err(error)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        // Looked at every so many steps of SQLite's machine.
        connection.progress_handler(1_000, Some(move || stopped.load(Ordering::Relaxed)));
        // One chunk waits while the next is read.
        let (sender, receiver) = sync_channel(1);
        let run = run.clone();
        let thread = std::thread::spawn(move || send_rows(connection, &statement, &run, &sender));
        Ok(Stream {
            reading: Some((receiver, thread)),
            stop,
        })
    }

    fn end(&mut self) {
        let Some((receiver, thread)) = self.reading.take() else {
            return;
        };
        self.stop.store(true, Ordering::Relaxed);
        // A thread that waits to send hears that nobody will receive.
        drop(receiver);
        // A panic of the thread has been told of as it happened.
        let _ = thread.join();
    }
}

impl Iterator for Stream {
    type Item = Result<Vec<Vec<Value>>>;

    fn next(&mut self) -> Option<Self::Item> {
        let (receiver, _) = self.reading.as_ref()?;
        let last = match receiver.recv() {
            Ok(Message::Chunk(chunk)) => return Some(Ok(chunk)),
            Ok(Message::Done) => None,
            Ok(Message::Failed(error)) => Some(Err(error)),
            // Not the end of the rows: the thread is gone without saying so.
            Err(_) => Some(Err(PackageError::new("the reading thread failed"))),
        };
        self.end();
        last
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.end();
    }
}

/// What the thread of a `Stream` does.
fn send_rows(
    connection: rusqlite::Connection,
    statement: &Statement,
    run: &Run,
    sender: &SyncSender<Message>,
) {
    let gone = || PackageError::new("nobody reads the rows");
    let send = |message| sender.send(message).map_err(|_| gone());
    let mut chunk = Vec::new();
    let stepped = step(&connection, statement, run, |row| {
        chunk.push(row);
        if chunk.len() == BATCH_ROWS {
            send(Message::Chunk(std::mem::take(&mut chunk)))?;
        }
        Ok(())
    });
    let last = stepped.and_then(|()| match chunk.is_empty() {
        true => Ok(()),
        false => send(Message::Chunk(chunk)),
    });
    // Where this fails too, there is nobody to tell.
    let _ = send(match last {
        Ok(()) => Message::Done,
        Err(error) => Message::Failed(error),
    });
}

enum Message {
    Chunk(Vec<Vec<Value>>),
    Done,
    Failed(PackageError),
}

/// Gives each row of `statement` to `take`.
fn step(
    connection: &rusqlite::Connection,
    statement: &Statement,
    run: &Run,
    mut take: impl FnMut(Vec<Value>) -> Result<()>,
) -> Result<()> {
    let error = |e: rusqlite::Error| PackageError::new(e.to_string());
    let parameters = statement.parameters.iter().map(|p| match p {
        Parameter::One(value) => parameter(value),
        Parameter::Many(_) => unreachable!("SQLite binds one value at a time"),
    });
    let mut prepared = connection.prepare_cached(&statement.sql).map_err(error)?;
    let mut found = prepared
        .query(params_from_iter(parameters))
        .map_err(error)?;
    let types: Vec<&PrimitiveType> = statement
        .columns
        .iter()
        .map(|ty| ty.kind.as_primitive().expect("columns are scalar"))
        .collect();
    let mut count = 0;
    while let Some(row) = found.next().map_err(error)? {
        if count % BATCH_ROWS == 0 && run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        count += 1;
        let values = types
            .iter()
            .enumerate()
            .map(|(i, ty)| Ok(value(row.get_ref(i)?, ty)))
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(error)?;
        take(values)?;
    }
    Ok(())
}

/// A connection that changes nothing. A missing file is an error. Where the
/// file may be written it is opened so, as only then can it be read after a
/// writer that was killed: its journal has to be rolled back.
fn read_only(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    let open = |access: OpenFlags| {
        let flags = access | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        rusqlite::Connection::open_with_flags(path, flags)
    };
    let writable = open(OpenFlags::SQLITE_OPEN_READ_WRITE).and_then(|connection| {
        connection.execute_batch("PRAGMA query_only = ON")?;
        Ok(connection)
    });
    let connection = match writable {
        Ok(connection) => connection,
        Err(_) => open(OpenFlags::SQLITE_OPEN_READ_ONLY)?,
    };
    register(&connection)?;
    Ok(connection)
}

fn parameter(value: &Value) -> SqlValue {
    match value {
        Value::Null => SqlValue::Null,
        Value::Int(n) => SqlValue::Integer(*n),
        Value::Float(x) => SqlValue::Real(*x),
        Value::Text(text) => SqlValue::Text(text.to_string()),
        Value::Bytes(bytes) => SqlValue::Blob(bytes.to_vec()),
        other => unreachable!("{other:?} is not bound"),
    }
}
