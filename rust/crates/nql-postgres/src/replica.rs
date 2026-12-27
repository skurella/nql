//! Keeping a table of a database equal to a value.

use nql::package::prelude::*;
use nql::package::Cause;
use nql_sql::{
    changed_rows, fenced, key_values, quote, Found, Kept, KeptTable, Row, Store, TableReplica,
    Update, ID, POSITIONS,
};
use postgres::types::ToSql;
use postgres::{Client, Transaction};
use serde::Deserialize;

use crate::message;
use crate::write::{column, declared, text};

/// The rows of one statement.
const CHUNK: usize = 10_000;

/// The ids of rows where the table holds them, and the texts of each column
/// that finds them or is written.
type Arrays<'a> = (Option<Vec<&'a [u8]>>, Vec<Vec<Option<String>>>);

/// The rows of `unnest`, the casts of the columns written, and what finds a
/// row of the table `t`.
struct Source {
    from: String,
    casts: Vec<String>,
    found: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepOptions {
    location: Option<String>,
    url: Option<String>,
    schema: Option<String>,
    table: String,
    #[serde(default, deserialize_with = "nql::package::one_or_many")]
    key: Vec<String>,
    #[serde(default)]
    replace: bool,
}

pub fn keep(options: Options) -> Result<Box<dyn Replica>> {
    let options: KeepOptions = options.parse()?;
    let store = PostgresStore {
        url: crate::url(options.location, options.url)?,
        schema: options.schema.unwrap_or_else(|| "public".to_string()),
        table: options.table,
        client: None,
    };
    Ok(Box::new(TableReplica::new(
        store,
        options.key,
        options.replace,
    )))
}

struct PostgresStore {
    url: String,
    schema: String,
    table: String,
    client: Option<Client>,
}

/// The names, types and nullability of a table's columns.
fn shape_of(
    client: &mut Transaction,
    table: &str,
) -> std::result::Result<Vec<(String, String, bool)>, postgres::Error> {
    let rows = client.query(
        "SELECT attname::text, format_type(atttypid, atttypmod), attnotnull FROM pg_attribute \
         WHERE attrelid = $1::text::regclass AND attnum > 0 AND NOT attisdropped ORDER BY attnum",
        &[&table],
    )?;
    Ok(rows
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect())
}

fn definition(table: &KeptTable) -> String {
    let columns: Vec<String> = table.columns.iter().map(|(n, t)| column(n, t)).collect();
    let columns = columns.join(", ");
    match table.keyed {
        true => format!("{columns}, PRIMARY KEY ({})", key_names(table).join(", ")),
        false => format!("{columns}, {} bytea PRIMARY KEY", quote(ID)),
    }
}

fn key_names(table: &KeptTable) -> Vec<String> {
    let names = table.key.iter();
    names.map(|&i| quote(&table.columns[i].0)).collect()
}

/// The columns of the constraints of one kind: `p`, the primary key, or `u`,
/// unique and checked at the commit.
fn constraints(
    client: &mut Transaction,
    table: &str,
    kind: &str,
) -> std::result::Result<Vec<Vec<String>>, postgres::Error> {
    let rows = client.query(
        "SELECT ARRAY(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY AS k(n, i) \
                      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.n \
                      ORDER BY k.i) \
         FROM pg_constraint c \
         WHERE c.conrelid = $1::text::regclass AND c.contype::text = $2 \
           AND (c.condeferred OR $2 = 'p')",
        &[&table, &kind],
    )?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

impl PostgresStore {
    fn error(&self, error: impl std::fmt::Display) -> PackageError {
        PackageError::new(format!("keeping table {}: {error}", self.name()))
    }

    fn failed(&self, error: postgres::Error) -> PackageError {
        let duplicate = error.as_db_error().filter(|e| e.code().code() == "23505");
        // 55P03: the lock was not there in time.
        let locked = error.code().is_some_and(|code| code.code() == "55P03");
        let failed = match duplicate.and_then(|e| e.detail()) {
            Some(detail) => self.error(format!("two rows have one key: {detail}")),
            None => self.error(message(error)),
        };
        match locked {
            true => failed.because(Cause::Busy),
            false => failed,
        }
    }

    fn client(&mut self) -> Result<Client> {
        match self.client.take() {
            Some(client) if !client.is_closed() => Ok(client),
            _ => {
                let mut client = crate::connect(&self.url)?;
                // Someone else's lock is not waited for without end: the view
                // says so and tries again, and can be stopped between tries.
                let set = client.batch_execute("SET lock_timeout = '5s'");
                set.map_err(|error| self.failed(error))?;
                Ok(client)
            }
        }
    }

    fn qualified(&self, table: &str) -> String {
        format!("{}.{}", quote(&self.schema), quote(table))
    }

    fn found(
        &self,
        client: &mut Client,
        table: &KeptTable,
    ) -> std::result::Result<Found, postgres::Error> {
        let mut transaction = client.transaction()?;
        let (positions, target) = (self.qualified(POSITIONS), self.qualified(&self.table));
        let exists = |t: &mut Transaction, name: &str| {
            let row = t.query_one("SELECT to_regclass($1) IS NOT NULL", &[&name])?;
            Ok::<bool, postgres::Error>(row.get(0))
        };
        let mut row = None;
        if exists(&mut transaction, &positions)? {
            let select = format!("SELECT n, at FROM {positions} WHERE name = $1");
            row = transaction.query_opt(&select, &[&self.table])?;
        }
        let n: Option<i64> = row.as_ref().map(|r| r.get(0));
        if !exists(&mut transaction, &target)? {
            return Ok(Found::Missing { n });
        }
        let Some(row) = row else {
            let why = "was not made by nq".to_string();
            return Ok(Found::Other { why, n });
        };
        // The server says what the columns would be.
        transaction.batch_execute(&format!(
            "CREATE TEMPORARY TABLE nq_shape ({}) ON COMMIT DROP",
            definition(table)
        ))?;
        let expected = shape_of(&mut transaction, "pg_temp.nq_shape")?;
        let held = shape_of(&mut transaction, &target)?;
        // The unique constraint of the key, which is the one checked at the
        // commit, and the primary key of a keyed table.
        let unique = constraints(&mut transaction, &target, "u")?;
        let primary = constraints(&mut transaction, &target, "p")?;
        transaction.rollback()?;
        let key: Vec<String> = table
            .key
            .iter()
            .map(|&i| table.columns[i].0.clone())
            .collect();
        let (keys, expected_keys) = match table.keyed {
            true => (primary, Some(&key)),
            false => (unique, (!key.is_empty()).then_some(&key)),
        };
        if keys.iter().ne(expected_keys) {
            let why = match keys.first() {
                Some(held) => format!("has another key: ({})", held.join(", ")),
                None => "was made without a key".to_string(),
            };
            return Ok(Found::Other { why, n });
        }
        if held != expected {
            let names: Vec<String> = held
                .into_iter()
                .map(|c| format!("{} {}", c.0, c.1))
                .collect();
            let why = format!("has other columns: {}", names.join(", "));
            return Ok(Found::Other { why, n });
        }
        Ok(Found::Ours {
            n: row.get(0),
            at: row.get(1),
        })
    }

    /// Moves the positions on; false where another writer has.
    fn mark(
        &self,
        transaction: &mut Transaction,
        kept: &Kept,
    ) -> std::result::Result<bool, postgres::Error> {
        let positions = self.qualified(POSITIONS);
        let rows = match kept.from {
            None => transaction.execute(
                &format!(
                    "INSERT INTO {positions} (name, n, at) VALUES ($1, 1, $2) \
                     ON CONFLICT DO NOTHING"
                ),
                &[&self.table, &kept.at],
            )?,
            Some(n) => transaction.execute(
                &format!("UPDATE {positions} SET n = n + 1, at = $2 WHERE name = $1 AND n = $3"),
                &[&self.table, &kept.at, &n],
            )?,
        };
        Ok(rows == 1)
    }

    fn create(
        &self,
        transaction: &mut Transaction,
        table: &KeptTable,
    ) -> std::result::Result<(), postgres::Error> {
        let target = self.qualified(&self.table);
        let mut sql = format!(
            "DROP TABLE IF EXISTS {target}; CREATE TABLE {target} ({})",
            definition(table)
        );
        if !table.keyed && !table.key.is_empty() {
            let key = key_names(table);
            // Checked at the commit, so that rows may trade keys.
            sql.push_str(&format!(
                "; ALTER TABLE {target} ADD UNIQUE ({}) DEFERRABLE INITIALLY DEFERRED",
                key.join(", ")
            ));
        }
        transaction.batch_execute(&sql)
    }

    /// The ids and, for each of `columns`, the texts of `rows`, as the
    /// parameters of `unnest`; a keyed table's rows are found by the texts of
    /// its key, which come first.
    fn arrays<'a>(
        &self,
        table: &KeptTable,
        columns: &[usize],
        rows: &'a [Row],
    ) -> Result<Arrays<'a>> {
        let texts = |values: &mut dyn Iterator<Item = &Value>, column: usize| {
            let (name, ty) = &table.columns[column];
            values
                .map(|value| text(value, ty))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| self.error(format!("column '{name}': {e}")))
        };
        let (ids, keys) = match table.keyed {
            true => {
                let keys = rows.iter().map(|r| key_values(&r.id));
                (None, keys.collect::<Result<Vec<_>>>()?)
            }
            false => (Some(rows.iter().map(|r| r.id.as_slice()).collect()), vec![]),
        };
        let mut arrays = Vec::new();
        if table.keyed {
            for (part, &column) in table.key.iter().enumerate() {
                arrays.push(texts(&mut keys.iter().map(|k| &k[part]), column)?);
            }
        }
        for (place, &column) in columns.iter().enumerate() {
            arrays.push(texts(&mut rows.iter().map(|r| &r.cells[place]), column)?);
        }
        Ok((ids, arrays))
    }

    /// `unnest(…) … AS u(nq_id, c0, …)`, or `u(k0, …, c0, …)`.
    fn source(table: &KeptTable, columns: &[usize]) -> Source {
        let cast = |name: String, i: usize| format!("u.{name}::{}", declared(&table.columns[i].1));
        let mut types = Vec::new();
        let mut names = Vec::new();
        let mut found = Vec::new();
        if table.keyed {
            for (part, &i) in table.key.iter().enumerate() {
                types.push("text[]");
                names.push(format!("k{part}"));
                let column = quote(&table.columns[i].0);
                found.push(format!("t.{column} = {}", cast(format!("k{part}"), i)));
            }
        } else {
            types.push("bytea[]");
            names.push(ID.to_string());
            found.push(format!("t.{} = u.{ID}", quote(ID)));
        }
        let mut casts = Vec::new();
        for (place, &i) in columns.iter().enumerate() {
            types.push("text[]");
            names.push(format!("c{place}"));
            casts.push(cast(format!("c{place}"), i));
        }
        let places: Vec<String> = types
            .iter()
            .enumerate()
            .map(|(i, ty)| format!("${}::{ty}", i + 1))
            .collect();
        Source {
            from: format!("unnest({}) AS u({})", places.join(", "), names.join(", ")),
            casts,
            found: found.join(" AND "),
        }
    }

    /// Runs `sql` over the arrays of each chunk of `rows`; the rows it changed.
    fn run(
        &self,
        transaction: &mut Transaction,
        sql: &str,
        table: &KeptTable,
        columns: &[usize],
        rows: &[Row],
    ) -> Result<u64> {
        let statement = transaction.prepare(sql).map_err(|e| self.failed(e))?;
        let mut changed = 0;
        for chunk in rows.chunks(CHUNK) {
            let (ids, texts) = self.arrays(table, columns, chunk)?;
            let mut parameters: Vec<&(dyn ToSql + Sync)> = Vec::new();
            if let Some(ids) = &ids {
                parameters.push(ids);
            }
            parameters.extend(texts.iter().map(|t| t as &(dyn ToSql + Sync)));
            changed += transaction
                .execute(&statement, &parameters)
                .map_err(|e| self.failed(e))?;
        }
        Ok(changed)
    }

    fn write(&self, transaction: &mut Transaction, kept: &Kept) -> Result<()> {
        let target = self.qualified(&self.table);
        let (table, writes) = (kept.table, &kept.writes);
        let missing = || {
            let error = self.error("a change of a row that is not there");
            error.because(Cause::StartOver)
        };
        if writes.clear && !kept.create {
            let sql = format!("DELETE FROM {target}");
            transaction
                .batch_execute(&sql)
                .map_err(|e| self.failed(e))?;
        }
        if !writes.delete.is_empty() {
            let rows: Vec<Row> = writes
                .delete
                .iter()
                .map(|id| Row {
                    id: id.clone(),
                    cells: Vec::new(),
                })
                .collect();
            let Source { from, found, .. } = Self::source(table, &[]);
            let sql = format!("DELETE FROM {target} AS t USING {from} WHERE {found}");
            if self.run(transaction, &sql, table, &[], &rows)? != rows.len() as u64 {
                return Err(missing());
            }
        }
        for Update { columns, rows } in &writes.update {
            let Source { from, casts, found } = Self::source(table, columns);
            let set: Vec<String> = columns
                .iter()
                .zip(&casts)
                .map(|(&i, cast)| format!("{} = {cast}", quote(&table.columns[i].0)))
                .collect();
            let sql = format!(
                "UPDATE {target} AS t SET {} FROM {from} WHERE {found}",
                set.join(", ")
            );
            if self.run(transaction, &sql, table, columns, rows)? != rows.len() as u64 {
                return Err(missing());
            }
        }
        if !writes.insert.is_empty() {
            let columns: Vec<usize> = (0..table.columns.len()).collect();
            let Source {
                from, mut casts, ..
            } = Self::source(table, &columns);
            let mut names: Vec<String> = table.columns.iter().map(|c| quote(&c.0)).collect();
            if !table.keyed {
                names.push(quote(ID));
                casts.push(format!("u.{ID}"));
            }
            let sql = format!(
                "INSERT INTO {target} ({}) SELECT {} FROM {from}",
                names.join(", "),
                casts.join(", ")
            );
            self.run(transaction, &sql, table, &columns, &writes.insert)?;
        }
        Ok(())
    }

    fn transact(&self, client: &mut Client, kept: &Kept) -> Result<u64> {
        let failed = |e| self.failed(e);
        if kept.from.is_none() {
            // Tables kept from the same moment make it one after another.
            client
                .batch_execute(&format!(
                    "BEGIN; SELECT pg_advisory_xact_lock(hashtext('nql positions')); \
                     CREATE TABLE IF NOT EXISTS {} \
                     (name text PRIMARY KEY, n bigint NOT NULL, at text); COMMIT",
                    self.qualified(POSITIONS)
                ))
                .map_err(failed)?;
        }
        let mut transaction = client.transaction().map_err(failed)?;
        // First, so that another writer waits here and then finds it moved.
        if !self.mark(&mut transaction, kept).map_err(failed)? {
            return Err(fenced(&self.name()));
        }
        if kept.create {
            self.create(&mut transaction, kept.table).map_err(failed)?;
        }
        let target = self.qualified(&self.table);
        if kept.rewrites() {
            let copy =
                format!("CREATE TEMPORARY TABLE nq_old ON COMMIT DROP AS SELECT * FROM {target}");
            transaction.batch_execute(&copy).map_err(failed)?;
        }
        self.write(&mut transaction, kept)?;
        let changed = match kept.rewrites() {
            true => {
                let key = match kept.table.keyed {
                    true => key_names(kept.table),
                    false => vec![quote(ID)],
                };
                let count = changed_rows(&target, "pg_temp.nq_old", &key);
                let row = transaction.query_one(&count, &[]).map_err(failed)?;
                row.get::<_, i64>(0).unsigned_abs()
            }
            false => kept.writes.rows(),
        };
        // Without statistics, a change of few rows may read them all.
        if kept.writes.clear && kept.writes.insert.len() >= CHUNK {
            let analyze = format!("ANALYZE {target}");
            transaction.batch_execute(&analyze).map_err(failed)?;
        }
        transaction.commit().map_err(failed)?;
        Ok(changed)
    }
}

impl Store for PostgresStore {
    fn look(&mut self, table: &KeptTable) -> Result<Found> {
        let mut client = self.client()?;
        let found = self.found(&mut client, table).map_err(|e| self.failed(e));
        self.client = Some(client);
        found
    }

    /// A transaction that is dropped rolls back.
    fn commit(&mut self, kept: &Kept) -> Result<u64> {
        let mut client = self.client()?;
        let result = self.transact(&mut client, kept);
        self.client = Some(client);
        result
    }

    fn table(&self) -> &str {
        &self.table
    }

    fn name(&self) -> String {
        format!("{}.{}", self.schema, self.table)
    }
}
