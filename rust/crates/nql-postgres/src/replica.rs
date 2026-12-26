//! Keeping a table of a database equal to a value.

use nql::package::prelude::*;
use nql_sql::{
    fenced, quote, Found, Kept, KeptTable, Row, Store, TableReplica, Update, ID, POSITIONS,
};
use postgres::types::ToSql;
use postgres::{Client, Transaction};
use serde::Deserialize;

use crate::message;
use crate::write::{column, declared, text};

/// The rows of one statement.
const CHUNK: usize = 10_000;

/// The ids of rows, and the texts of each of some columns.
type Arrays<'a> = (Vec<&'a [u8]>, Vec<Vec<Option<String>>>);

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
    format!("{}, {} bytea PRIMARY KEY", columns.join(", "), quote(ID))
}

impl PostgresStore {
    fn error(&self, error: impl std::fmt::Display) -> PackageError {
        PackageError(format!("keeping table {}: {error}", self.name()))
    }

    fn failed(&self, error: postgres::Error) -> PackageError {
        let duplicate = error.as_db_error().filter(|e| e.code().code() == "23505");
        match duplicate.and_then(|e| e.detail()) {
            Some(detail) => self.error(format!("two rows have one key: {detail}")),
            None => self.error(message(error)),
        }
    }

    fn client(&mut self) -> Result<Client> {
        match self.client.take() {
            Some(client) if !client.is_closed() => Ok(client),
            _ => crate::connect(&self.url),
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
        // commit.
        let keys = transaction.query(
            "SELECT ARRAY(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY AS k(n, i) \
                          JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.n \
                          ORDER BY k.i) \
             FROM pg_constraint c \
             WHERE c.conrelid = $1::text::regclass AND c.contype = 'u' AND c.condeferred",
            &[&target],
        )?;
        let keys: Vec<Vec<String>> = keys.iter().map(|r| r.get(0)).collect();
        transaction.rollback()?;
        let key: Vec<String> = table
            .key
            .iter()
            .map(|&i| table.columns[i].0.clone())
            .collect();
        if keys.iter().ne((!key.is_empty()).then_some(&key)) {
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
        if !table.key.is_empty() {
            let key: Vec<String> = table
                .key
                .iter()
                .map(|&i| quote(&table.columns[i].0))
                .collect();
            // Checked at the commit, so that rows may trade keys.
            sql.push_str(&format!(
                "; ALTER TABLE {target} ADD UNIQUE ({}) DEFERRABLE INITIALLY DEFERRED",
                key.join(", ")
            ));
        }
        transaction.batch_execute(&sql)
    }

    /// The ids and, for each of `columns`, the texts of `rows`, as the
    /// parameters of `unnest`.
    fn arrays<'a>(
        &self,
        table: &KeptTable,
        columns: &[usize],
        rows: &'a [Row],
    ) -> Result<Arrays<'a>> {
        let ids = rows.iter().map(|r| r.id.as_slice()).collect();
        let texts = columns
            .iter()
            .enumerate()
            .map(|(place, &i)| {
                let (name, ty) = &table.columns[i];
                rows.iter()
                    .map(|row| text(&row.cells[place], ty))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|e| self.error(format!("column '{name}': {e}")))
            })
            .collect::<Result<_>>()?;
        Ok((ids, texts))
    }

    /// `unnest(…) … AS u(nq_id, c0, …)` and the casts of the columns.
    fn source(table: &KeptTable, columns: &[usize]) -> (String, Vec<String>) {
        let mut places = vec!["$1::bytea[]".to_string()];
        let mut names = vec![ID.to_string()];
        let mut casts = Vec::new();
        for (place, &i) in columns.iter().enumerate() {
            places.push(format!("${}::text[]", place + 2));
            names.push(format!("c{place}"));
            casts.push(format!("u.c{place}::{}", declared(&table.columns[i].1)));
        }
        let from = format!("unnest({}) AS u({})", places.join(", "), names.join(", "));
        (from, casts)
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
            let mut parameters: Vec<&(dyn ToSql + Sync)> = vec![&ids];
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
        let id = quote(ID);
        let missing = || self.error("a change of a row that is not there");
        if writes.clear && !kept.create {
            let sql = format!("DELETE FROM {target}");
            transaction
                .batch_execute(&sql)
                .map_err(|e| self.failed(e))?;
        }
        for chunk in writes.delete.chunks(CHUNK) {
            let ids: Vec<&[u8]> = chunk.iter().map(Vec::as_slice).collect();
            let sql = format!("DELETE FROM {target} WHERE {id} = ANY($1)");
            let deleted = transaction
                .execute(&sql, &[&ids])
                .map_err(|e| self.failed(e))?;
            if deleted != ids.len() as u64 {
                return Err(missing());
            }
        }
        for Update { columns, rows } in &writes.update {
            let (from, casts) = Self::source(table, columns);
            let set: Vec<String> = columns
                .iter()
                .zip(&casts)
                .map(|(&i, cast)| format!("{} = {cast}", quote(&table.columns[i].0)))
                .collect();
            let sql = format!(
                "UPDATE {target} AS t SET {} FROM {from} WHERE t.{id} = u.{ID}",
                set.join(", ")
            );
            if self.run(transaction, &sql, table, columns, rows)? != rows.len() as u64 {
                return Err(missing());
            }
        }
        if !writes.insert.is_empty() {
            let columns: Vec<usize> = (0..table.columns.len()).collect();
            let (from, casts) = Self::source(table, &columns);
            let names: Vec<String> = table.columns.iter().map(|c| quote(&c.0)).collect();
            let sql = format!(
                "INSERT INTO {target} ({id}, {}) SELECT u.{ID}, {} FROM {from}",
                names.join(", "),
                casts.join(", ")
            );
            self.run(transaction, &sql, table, &columns, &writes.insert)?;
        }
        Ok(())
    }

    fn transact(&self, client: &mut Client, kept: &Kept) -> Result<()> {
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
        self.write(&mut transaction, kept)?;
        // Without statistics, a change of few rows may read them all.
        if kept.writes.clear && kept.writes.insert.len() >= CHUNK {
            let analyze = format!("ANALYZE {}", self.qualified(&self.table));
            transaction.batch_execute(&analyze).map_err(failed)?;
        }
        transaction.commit().map_err(failed)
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
    fn commit(&mut self, kept: &Kept) -> Result<()> {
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
