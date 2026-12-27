//! Reading a database: its schema from the catalogs, and its rows.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use nql::package::prelude::*;
use nql::package::BATCH_ROWS;
use nql::types::ty::NqlType;
use nql_sql::{
    quote, Column, Connection, Dialect, ForeignKey, Parameter, Rows, Schema, SqlColumn, SqlKind,
    Statement, Table,
};
use postgres::fallible_iterator::FallibleIterator;
use postgres::types::ToSql;
use postgres::Client;

use crate::decode::{decode, Raw};
use crate::log::PgLog;
use crate::message;
use crate::types;

/// How to follow the tables: the source's options.
#[derive(Default)]
pub struct Following {
    pub slot: Option<String>,
    pub publication: Option<String>,
}

pub fn open(url: &str, schema: &str, following: Following, source: &str) -> Result<Source> {
    let mut client = crate::connect(url)?;
    let doing = format!("reading the schema '{schema}'");
    let found = client
        .query_one(
            "SELECT current_database()::text, \
             EXISTS (SELECT FROM pg_namespace WHERE nspname = $1)",
            &[&schema],
        )
        .map_err(|e| PackageError::new(message(e)).while_(&doing))?;
    let name: String = found.get(0);
    if !found.get::<_, bool>(1) {
        return Err(PackageError::new(format!(
            "database '{name}' has no schema '{schema}'"
        )));
    }
    let tables =
        tables(&mut client, schema).map_err(|e| PackageError::new(message(e)).while_(&doing))?;
    let log = PgLog {
        url: url.to_string(),
        tables: tables.clone(),
        slot: following.slot,
        publication: following.publication,
        source: source.to_string(),
    };
    let database = Postgres {
        url: url.to_string(),
        idle: Arc::new(Mutex::new(vec![client])),
        log: Arc::new(log),
    };
    Ok(nql_sql::database(&name, Schema { tables }, database))
}

struct Postgres {
    url: String,
    /// The connections no run is reading with.
    idle: Arc<Mutex<Vec<Client>>>,
    /// The one log of all tables.
    log: Arc<PgLog>,
}

impl Postgres {
    /// The connection that all reads of `run` use, in one transaction, so that
    /// they see one snapshot. It ends with the run.
    fn session(&self, run: &Run) -> Result<Arc<Mutex<Session>>> {
        let key = format!("postgres:{:p}", Arc::as_ptr(&self.idle));
        let held = run.state(&key, || {
            let idle = self.idle.lock().expect("the connections").pop();
            let mut client = match idle {
                Some(client) if !client.is_closed() => client,
                _ => crate::connect(&self.url)?,
            };
            client
                .batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .map_err(|e| PackageError::new(message(e)))?;
            let session = Session {
                client: Some(client),
                named: 0,
                idle: self.idle.clone(),
            };
            Ok(Held(Arc::new(Mutex::new(session))))
        })?;
        Ok(held.0.clone())
    }
}

/// What a run keeps.
struct Held(Arc<Mutex<Session>>);

/// A connection in a run's transaction, which ends when the run and every
/// cursor have let go of it.
struct Session {
    client: Option<Client>,
    /// How many cursors there have been, to name the next.
    named: u64,
    idle: Arc<Mutex<Vec<Client>>>,
}

impl Session {
    fn client(&mut self) -> &mut Client {
        self.client.as_mut().expect("held until dropped")
    }

    fn declare(&mut self, statement: &Statement) -> Result<String> {
        self.named += 1;
        let name = format!("nql_{}", self.named);
        let sql = format!("DECLARE {name} NO SCROLL CURSOR FOR {}", statement.sql);
        query(self.client(), &sql, &statement.parameters, 0)?;
        Ok(name)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let Some(mut client) = self.client.take() else {
            return;
        };
        // A failed statement's transaction rolls back here; where this fails
        // the connection is lost.
        if client.batch_execute("COMMIT").is_ok() {
            if let Ok(mut idle) = self.idle.lock() {
                idle.push(client);
            }
        }
    }
}

/// The first `width` columns of the rows of `sql`.
pub(crate) fn query(
    client: &mut Client,
    sql: &str,
    parameters: &[Parameter],
    width: usize,
) -> Result<Vec<Vec<Value>>> {
    let error = |e| PackageError::new(message(e));
    let one: Vec<Option<String>> = parameters
        .iter()
        .map(|p| match p {
            Parameter::One(Value::Text(text)) => Some(text.to_string()),
            _ => None,
        })
        .collect();
    let parameters: Vec<&(dyn ToSql + Sync)> = parameters
        .iter()
        .zip(&one)
        .map(|(p, one)| match p {
            Parameter::Many(texts) => texts as &(dyn ToSql + Sync),
            Parameter::One(_) => one as &(dyn ToSql + Sync),
        })
        .collect();
    let mut found = client.query_raw(sql, parameters).map_err(error)?;
    let mut rows = Vec::new();
    while let Some(row) = found.next().map_err(error)? {
        let values = row
            .columns()
            .iter()
            .take(width)
            .enumerate()
            .map(|(i, column)| Ok(decode(column.type_(), row.try_get::<_, Raw>(i)?.0)))
            .collect::<std::result::Result<Vec<_>, postgres::Error>>()
            .map_err(error)?;
        rows.push(values);
    }
    Ok(rows)
}

impl Connection for Postgres {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    fn feed(&self, table: &Table) -> Option<Feed> {
        let names = match table.primary_key.is_empty() {
            true => Names::Whole,
            false => Names::Fields(table.primary_key.clone()),
        };
        Some(Feed {
            log: self.log.clone(),
            table: table.name.clone(),
            names,
            grows: false,
            appends: false,
        })
    }

    fn fetch(&self, statement: &Statement, run: &Run) -> Result<Vec<Vec<Value>>> {
        if run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        let session = self.session(run)?;
        let mut session = session.lock().expect("the connection");
        let width = statement.columns.len();
        query(
            session.client(),
            &statement.sql,
            &statement.parameters,
            width,
        )
    }

    fn stream(&self, statement: Statement, run: &Run) -> Result<Rows> {
        let session = self.session(run)?;
        let name = session
            .lock()
            .expect("the connection")
            .declare(&statement)?;
        Ok(Box::new(Cursor {
            session,
            name,
            width: statement.columns.len(),
            open: true,
        }))
    }
}

/// The rows of a cursor, fetched as they are asked for. Dropping it closes it.
struct Cursor {
    session: Arc<Mutex<Session>>,
    name: String,
    width: usize,
    open: bool,
}

impl Cursor {
    fn close(&mut self) {
        if !std::mem::replace(&mut self.open, false) {
            return;
        }
        // A poisoned lock: a panic is already on its way.
        let Ok(mut session) = self.session.lock() else {
            return;
        };
        // In a failed transaction this fails too, and its end closes all.
        let _ = session
            .client()
            .batch_execute(&format!("CLOSE {}", self.name));
    }
}

impl Iterator for Cursor {
    type Item = Result<Vec<Vec<Value>>>;

    fn next(&mut self) -> Option<Self::Item> {
        if !self.open {
            return None;
        }
        let fetch = format!("FETCH {BATCH_ROWS} FROM {}", self.name);
        let rows = {
            let mut session = self.session.lock().expect("the connection");
            query(session.client(), &fetch, &[], self.width)
        };
        let last = match &rows {
            Ok(rows) => rows.len() < BATCH_ROWS,
            Err(_) => true,
        };
        if last {
            self.close();
        }
        match rows {
            Ok(rows) if rows.is_empty() => None,
            rows => Some(rows),
        }
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        self.close();
    }
}

/// A row of `pg_type`.
struct TypeRow {
    schema: String,
    name: String,
    /// `b`ase, `e`num, `d`omain, `c`omposite, `r`ange, …
    kind: i8,
    base: u32,
    base_modifier: i32,
    not_null: bool,
    element: u32,
    relation: u32,
    length: i16,
}

struct Catalog {
    types: HashMap<u32, TypeRow>,
    labels: HashMap<u32, Vec<String>>,
    /// The attributes of composite types: name, type, type modifier.
    attributes: HashMap<u32, Vec<(String, u32, i32)>>,
    utf8: bool,
}

/// What a type of the database is in NQL.
struct Mapped {
    ty: NqlType,
    sql: SqlColumn,
    /// Whether `decode` reads its binary form, here or inside another.
    binary: bool,
}

impl Mapped {
    fn scalar(ty: &PrimitiveType, sql: SqlColumn) -> Mapped {
        Mapped {
            ty: primitive(ty),
            sql,
            binary: true,
        }
    }
}

fn with(kind: SqlKind, operand: &str, key: Option<(&str, &str)>) -> SqlColumn {
    SqlColumn {
        kind,
        select: "{}".to_string(),
        equality: Some(operand.to_string()),
        order: Some(operand.to_string()),
        key: key.map(|(operand, ty)| (operand.to_string(), ty.to_string())),
        null_test: true,
        wrong: None,
        differs: None,
        extreme: None,
    }
}

/// A column of texts in a database that is not UTF-8: a literal or a key may
/// have no form in it, which is an error to Postgres and not to NQL.
fn not_compared(mut sql: SqlColumn) -> SqlColumn {
    sql.equality = None;
    sql.order = None;
    sql.key = None;
    sql
}

/// A column whose values are its texts, compared as they are read.
fn as_text(name: &str) -> SqlColumn {
    let mut sql = with(
        SqlKind::Opaque(name.to_string()),
        "{}::text",
        Some(("{}::text", "text")),
    );
    sql.select = "{}::text".to_string();
    // NQL gives the values of such a type no order.
    sql.order = None;
    sql
}

impl Catalog {
    /// The modifier of `numeric(p,s)`: a precision, and a signed scale.
    fn numeric_limits(modifier: i32) -> Option<(u32, u32)> {
        if modifier < 4 {
            return None;
        }
        let packed = modifier - 4;
        let precision = (packed >> 16) & 0xffff;
        let scale = ((packed & 0x7ff) ^ 1024) - 1024;
        Some((precision as u32, u32::try_from(scale).ok()?))
    }

    fn map(&self, oid: u32, modifier: i32, deterministic: bool) -> Mapped {
        let row = &self.types[&oid];
        let name = match row.schema.as_str() {
            "pg_catalog" | "public" => row.name.clone(),
            schema => format!("{schema}.{}", row.name),
        };
        match row.kind as u8 {
            b'd' => {
                let modifier = row.base_modifier;
                return self.map(row.base, modifier, deterministic);
            }
            b'e' => {
                let labels = self.labels.get(&oid).cloned().unwrap_or_default();
                let mut sql = as_text(&name);
                sql.kind = SqlKind::Enum {
                    name: format!("{}.{}", quote(&row.schema), quote(&row.name)),
                    labels: labels.iter().map(|l| l.as_str().into()).collect(),
                };
                sql.select = "{}".to_string();
                sql.order = Some("{}::text COLLATE \"C\"".to_string());
                if !self.utf8 {
                    sql = not_compared(sql);
                }
                return Mapped::scalar(&types::enumeration(&name, labels), sql);
            }
            b'c' => return self.composite(row.relation, &name),
            _ => {}
        }
        if row.element != 0 && row.length == -1 && row.name.starts_with('_') {
            return self.array(row.element, modifier, deterministic, &name);
        }
        if row.schema != "pg_catalog" {
            return self.other(&name);
        }
        let length = u32::try_from(modifier - 4).ok();
        let int = |bits: u32| SqlKind::Int {
            min: i64::MIN >> (64 - bits),
            max: i64::MAX >> (64 - bits),
        };
        let plain = |kind, key: &str| SqlColumn::plain(kind, key);
        match row.name.as_str() {
            "int2" => Mapped::scalar(&types::int2(), plain(int(16), "int8")),
            "int4" => Mapped::scalar(&types::int4(), plain(int(32), "int8")),
            "int8" => Mapped::scalar(&types::int8(), plain(int(64), "int8")),
            "numeric" => {
                let ty = types::numeric(Self::numeric_limits(modifier));
                let precision = match ty.domain() {
                    Domain::Decimal { precision, .. } => *precision,
                    _ => None,
                };
                let bounded = precision.is_some();
                let mut sql = plain(SqlKind::Decimal { precision }, "numeric");
                // What `decode` reads as an error, exactly.
                sql.wrong = Some(if bounded {
                    "{} = 'NaN'::numeric".to_string()
                } else {
                    "{} IN ('NaN'::numeric, 'Infinity'::numeric, '-Infinity'::numeric) \
                     OR scale({}) > 38 OR length(ltrim(translate({}::text, '-.', ''), '0')) > 38"
                        .to_string()
                });
                Mapped::scalar(&ty, sql)
            }
            // A float key would find NaN, which NQL has equal to nothing.
            "float4" | "float8" => {
                let ty = match row.name.as_str() {
                    "float4" => types::float4(),
                    _ => types::float8(),
                };
                let mut sql = plain(SqlKind::Float, "float8");
                sql.key = None;
                Mapped::scalar(&ty, sql)
            }
            "bool" => Mapped::scalar(&PrimitiveType::bool(), plain(SqlKind::Bool, "bool")),
            "text" | "varchar" | "name" => {
                let ty = match row.name.as_str() {
                    "varchar" => types::characters("varchar", length),
                    _ => types::text(),
                };
                let collated = "{} COLLATE \"C\"";
                // Under a nondeterministic collation, unequal texts are `=`.
                let equal = if deterministic { "{}" } else { collated };
                let mut sql = with(SqlKind::Text, equal, Some((equal, "text")));
                // Bytes are in code point order in UTF-8.
                sql.order = self.utf8.then(|| collated.to_string());
                if !self.utf8 {
                    sql = not_compared(sql);
                }
                Mapped::scalar(&ty, sql)
            }
            // `char(n)` ignores trailing spaces, which its values have here.
            "bpchar" => {
                let mut sql = SqlColumn::read_only();
                sql.null_test = true;
                Mapped::scalar(&types::characters("char", length), sql)
            }
            "bytea" => Mapped::scalar(&types::bytea(), plain(SqlKind::Bytes, "bytea")),
            "date" => {
                let mut sql = plain(SqlKind::Date, "date");
                sql.wrong = Some("NOT isfinite({})".to_string());
                Mapped::scalar(&types::date(), sql)
            }
            "timestamp" | "timestamptz" => {
                let zoned = row.name == "timestamptz";
                let mut sql = plain(SqlKind::Timestamp { zoned }, &row.name);
                sql.wrong = Some("NOT isfinite({})".to_string());
                Mapped::scalar(&types::timestamp(zoned), sql)
            }
            "uuid" => {
                // The canonical text orders as the value does, and a key that
                // is one finds its row by the index.
                let mut sql = as_text(&name);
                sql.select = "{}".to_string();
                sql.key = Some(("{}".to_string(), "uuid".to_string()));
                Mapped::scalar(&types::opaque(&name), sql)
            }
            "json" | "jsonb" => Mapped {
                // JSON's own null is a null.
                ty: optional(primitive(&PrimitiveType::new("dynamic"))),
                sql: SqlColumn::read_only(),
                binary: true,
            },
            _ => self.other(&name),
        }
    }

    fn other(&self, name: &str) -> Mapped {
        let mut sql = as_text(name);
        if !self.utf8 {
            sql = not_compared(sql);
        }
        Mapped {
            ty: primitive(&types::opaque(name)),
            sql,
            binary: false,
        }
    }

    fn array(&self, element: u32, modifier: i32, deterministic: bool, name: &str) -> Mapped {
        let item = self.map(element, modifier, deterministic);
        let mut sql = SqlColumn::read_only();
        sql.null_test = true;
        if !item.binary {
            // Elements read as their texts, where they are scalars.
            if item.ty.kind.as_primitive().is_none() {
                return self.other(name);
            }
            sql.select = "{}::text[]".to_string();
        }
        Mapped {
            ty: list(optional(item.ty)),
            sql,
            binary: item.binary,
        }
    }

    /// A struct, where every field is read in binary.
    fn composite(&self, relation: u32, name: &str) -> Mapped {
        let attributes = self.attributes.get(&relation).cloned().unwrap_or_default();
        let mut fields = Vec::new();
        for (field_name, oid, modifier) in attributes {
            let item = self.map(oid, modifier, true);
            if !item.binary {
                return self.other(name);
            }
            fields.push(field(&field_name, optional(item.ty)));
        }
        Mapped {
            ty: NqlType::structure(fields, false),
            sql: SqlColumn::read_only(),
            binary: true,
        }
    }
}

fn catalog(client: &mut Client) -> std::result::Result<Catalog, postgres::Error> {
    let types = client
        .query(
            "SELECT t.oid, n.nspname::text, t.typname::text, t.typtype, t.typbasetype, \
             t.typtypmod, t.typnotnull, t.typelem, t.typrelid, t.typlen \
             FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace",
            &[],
        )?
        .into_iter()
        .map(|row| {
            let ty = TypeRow {
                schema: row.get(1),
                name: row.get(2),
                kind: row.get(3),
                base: row.get(4),
                base_modifier: row.get(5),
                not_null: row.get(6),
                element: row.get(7),
                relation: row.get(8),
                length: row.get(9),
            };
            (row.get(0), ty)
        })
        .collect();
    let mut labels: HashMap<u32, Vec<String>> = HashMap::new();
    for row in client.query(
        "SELECT enumtypid, enumlabel::text FROM pg_enum ORDER BY enumtypid, enumsortorder",
        &[],
    )? {
        labels.entry(row.get(0)).or_default().push(row.get(1));
    }
    let mut attributes: HashMap<u32, Vec<(String, u32, i32)>> = HashMap::new();
    for row in client.query(
        "SELECT a.attrelid, a.attname::text, a.atttypid, a.atttypmod FROM pg_attribute a \
         JOIN pg_type t ON t.typrelid = a.attrelid AND t.typtype = 'c' \
         WHERE a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attrelid, a.attnum",
        &[],
    )? {
        let attribute = (row.get(1), row.get(2), row.get(3));
        attributes.entry(row.get(0)).or_default().push(attribute);
    }
    let encoding: String = client
        .query_one("SELECT current_setting('server_encoding')", &[])?
        .get(0);
    Ok(Catalog {
        types,
        labels,
        attributes,
        utf8: encoding == "UTF8",
    })
}

/// The tables and views of `schema`.
fn tables(client: &mut Client, schema: &str) -> std::result::Result<Vec<Table>, postgres::Error> {
    let catalog = catalog(client)?;
    let columns = client.query(
        "SELECT c.relname::text, c.relkind, a.attname::text, a.atttypid, a.atttypmod, \
         a.attnotnull, coalesce(l.collisdeterministic, true) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
         LEFT JOIN pg_collation l ON l.oid = a.attcollation \
         WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
         AND NOT c.relispartition ORDER BY c.relname, a.attnum",
        &[&schema],
    )?;
    let mut tables: Vec<Table> = Vec::new();
    for row in columns {
        let table: String = row.get(0);
        if tables.last().is_none_or(|t| t.name != table) {
            let kind = row.get::<_, i8>(1) as u8;
            tables.push(Table {
                namespace: Some(schema.to_string()),
                name: table,
                view: matches!(kind, b'v' | b'm'),
                columns: Vec::new(),
                primary_key: Vec::new(),
                // Where the rows lie, which a table without a key is read by;
                // a partition is a table of its own. A primary key replaces it.
                row_order: matches!(kind, b'r' | b'p' | b'm')
                    .then(|| vec!["tableoid".to_string(), "ctid".to_string()]),
                foreign_keys: Vec::new(),
            });
        }
        let Some(name) = row.get::<_, Option<String>>(2) else {
            continue;
        };
        let oid: u32 = row.get(3);
        let mapped = catalog.map(oid, row.get(4), row.get(6));
        let mut not_null: bool = row.get(5);
        // A domain may forbid null itself.
        not_null |= catalog.types[&oid].not_null;
        let mut ty = mapped.ty;
        if !not_null {
            ty = optional(ty);
        }
        let column = Column {
            name,
            ty,
            sql: mapped.sql,
        };
        tables.last_mut().expect("pushed").columns.push(column);
    }
    let constraints = client.query(
        "SELECT con.contype, c.relname::text, f.relname::text, \
         ARRAY(SELECT a.attname::text FROM unnest(con.conkey) WITH ORDINALITY AS k(n, i) \
               JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.n ORDER BY k.i), \
         ARRAY(SELECT a.attname::text FROM unnest(con.confkey) WITH ORDINALITY AS k(n, i) \
               JOIN pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.n ORDER BY k.i) \
         FROM pg_constraint con JOIN pg_class c ON c.oid = con.conrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         LEFT JOIN pg_class f ON f.oid = con.confrelid AND f.relnamespace = c.relnamespace \
         WHERE n.nspname = $1 AND con.contype IN ('p', 'f') AND con.conparentid = 0 \
         ORDER BY c.relname, con.oid",
        &[&schema],
    )?;
    for row in constraints {
        let name: String = row.get(1);
        let Some(table) = tables.iter_mut().find(|t| t.name == name) else {
            continue;
        };
        if row.get::<_, i8>(0) as u8 == b'p' {
            table.primary_key = row.get(3);
            // Texts by code point, as NQL orders them, whatever their collation.
            let term = |name: &String| {
                let kind = table.column(name).map(|column| &column.ty.kind);
                let domain = kind
                    .and_then(|kind| kind.as_primitive())
                    .map(|p| p.domain());
                match domain {
                    Some(Domain::Text { .. }) => format!("{} COLLATE \"C\"", quote(name)),
                    _ => quote(name),
                }
            };
            table.row_order = Some(table.primary_key.iter().map(term).collect());
        } else if let Some(referenced) = row.get::<_, Option<String>>(2) {
            // A key into another schema finds no table here.
            table.foreign_keys.push(ForeignKey {
                columns: row.get(3),
                table: referenced,
                referenced: row.get(4),
            });
        }
    }
    Ok(tables)
}
