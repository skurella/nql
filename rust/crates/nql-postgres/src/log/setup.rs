//! What following needs of the server: logical WAL, a publication of the
//! tables and a slot.

use nql::package::Cause;
use std::thread;
use std::time::{Duration, Instant};

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use nql::package::prelude::*;
use nql_sql::quote;
use postgres::Client;

use super::position::parse_lsn;
use super::table::Followed;
use crate::message;

/// The publication used where the source names none.
const PUBLICATION: &str = "nql";

fn failed(error: postgres::Error) -> PackageError {
    PackageError::new(message(error))
}

pub fn check_wal_level(client: &mut Client) -> Result<()> {
    let level: String = client
        .query_one("SELECT current_setting('wal_level')", &[])
        .map_err(failed)?
        .get(0);
    if level != "logical" {
        return Err(PackageError::new(format!(
            "following needs wal_level = logical, and it is '{level}': set it in \
             postgresql.conf (ALTER SYSTEM SET wal_level = logical) and restart the server"
        )));
    }
    Ok(())
}

/// Makes the publication `named` publish all of `tables`, and gives its name.
/// Followers that start together do this one after another.
/// One the source names is created where it is missing but not altered; with
/// `create` false (going on from a position) nothing is created.
pub fn publication(
    client: &mut Client,
    named: Option<&str>,
    tables: &[Followed],
    create: bool,
) -> Result<String> {
    let name = named.unwrap_or(PUBLICATION);
    client.batch_execute("BEGIN").map_err(failed)?;
    let made = client
        .execute(
            "SELECT pg_advisory_xact_lock(hashtext('nql publication'), hashtext($1))",
            &[&name],
        )
        .map_err(failed)
        .and_then(|_| published(client, name, named.is_some(), tables, create));
    let end = if made.is_ok() { "COMMIT" } else { "ROLLBACK" };
    client.batch_execute(end).map_err(failed)?;
    made.map(|()| name.to_string())
}

/// As [`publication`], within its transaction. `named`: the source names it.
fn published(
    client: &mut Client,
    name: &str,
    named: bool,
    tables: &[Followed],
    create: bool,
) -> Result<()> {
    let quoted = quote(name);
    let list = |tables: &[&Followed]| {
        let names: Vec<String> = tables.iter().map(|t| t.full_name()).collect();
        names.join(", ")
    };
    let all: Vec<&Followed> = tables.iter().collect();
    let make = format!(
        "CREATE PUBLICATION {quoted} FOR TABLE {} WITH (publish_via_partition_root = true)",
        list(&all)
    );
    let found = client
        .query_opt(
            "SELECT pubinsert AND pubupdate AND pubdelete AND pubtruncate, pubviaroot \
             FROM pg_publication WHERE pubname = $1",
            &[&name],
        )
        .map_err(failed)?;
    let Some(found) = found else {
        if !create {
            return Err(PackageError::new(format!(
                "publication '{name}' is gone, and the changes since the position cannot be \
                 read without it: start again without a position"
            ))
            .because(Cause::Refused));
        }
        client.batch_execute(&make).map_err(|e| {
            PackageError::new(format!(
                "publication '{name}' is missing and could not be created ({}): run {make}",
                message(e)
            ))
        })?;
        return Ok(());
    };
    if !found.get::<_, bool>(0) {
        return Err(PackageError::new(format!(
            "publication '{name}' leaves changes out: run ALTER PUBLICATION {quoted} \
             SET (publish = 'insert, update, delete, truncate')"
        )));
    }

    // What it publishes of each table.
    let published = client
        .query(
            "SELECT schemaname::text, tablename::text, to_jsonb(p)->>'rowfilter', \
             ARRAY(SELECT jsonb_array_elements_text(coalesce(\
             nullif(to_jsonb(p)->'attnames', 'null'), '[]'))) \
             FROM pg_publication_tables p WHERE pubname = $1",
            &[&name],
        )
        .map_err(failed)?;
    let mut missing = Vec::new();
    for table in tables {
        let row = published.iter().find(|r| {
            (r.get::<_, String>(0), r.get::<_, String>(1))
                == (table.schema.clone(), table.name.clone())
        });
        let Some(row) = row else {
            missing.push(table);
            continue;
        };
        if row.get::<_, Option<String>>(2).is_some() {
            return Err(PackageError::new(format!(
                "publication '{name}' filters the rows of {}",
                table.full_name()
            )));
        }
        let columns: Vec<String> = row.get(3);
        let left_out = table
            .columns
            .iter()
            .find(|c| c.wanted && !columns.is_empty() && !columns.contains(&c.name));
        if let Some(column) = left_out {
            return Err(PackageError::new(format!(
                "publication '{name}' leaves out column '{}' of {}",
                column.name,
                table.full_name()
            )));
        }
    }
    if !found.get::<_, bool>(1) {
        let partitioned = client
            .query(
                "SELECT oid FROM pg_class WHERE relkind = 'p' AND oid = ANY($1)",
                &[&tables.iter().map(|t| t.oid).collect::<Vec<_>>()],
            )
            .map_err(failed)?;
        if !partitioned.is_empty() {
            return Err(PackageError::new(format!(
                "publication '{name}' sends the changes of partitions as their own: run \
                 ALTER PUBLICATION {quoted} SET (publish_via_partition_root = true)"
            )));
        }
    }
    if !missing.is_empty() {
        let add = format!("ALTER PUBLICATION {quoted} ADD TABLE {}", list(&missing));
        // Only the default one is ours to alter.
        if named || !create {
            return Err(PackageError::new(format!(
                "publication '{name}' does not publish {}: run {add}",
                list(&missing)
            )));
        }
        client.batch_execute(&add).map_err(|e| {
            PackageError::new(format!("publication '{name}': {}: run {add}", message(e)))
        })?;
    }
    Ok(())
}

/// A permanent slot's place: where it is confirmed to.
struct Slot {
    confirmed: u64,
}

fn found(client: &mut Client, name: &str) -> Result<Option<Slot>> {
    let row = client
        .query_opt(
            "SELECT coalesce(plugin::text, ''), coalesce(database = current_database(), false), \
             active, coalesce(confirmed_flush_lsn::text, '0/0'), \
             coalesce(to_jsonb(s)->>'wal_status', '') \
             FROM pg_replication_slots s WHERE slot_name = $1",
            &[&name],
        )
        .map_err(failed)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let fail = |what: &str| Err(PackageError::new(format!("slot '{name}' {what}")));
    if row.get::<_, String>(0) != "pgoutput" || !row.get::<_, bool>(1) {
        return fail("is not a pgoutput slot of this database");
    }
    if row.get(2) {
        return fail("is being read by another process");
    }
    if row.get::<_, String>(4) == "lost" {
        return fail(
            "has lost changes, as the server kept too little WAL: drop it and start again",
        )
        .map_err(|error| error.because(Cause::Refused));
    }
    let confirmed = parse_lsn(&row.get::<_, String>(3)).unwrap_or(0);
    Ok(Some(Slot { confirmed }))
}

/// Creates the slot and gives the place its changes start at.
fn create(client: &mut Client, name: &str, temporary: bool) -> Result<u64> {
    // This waits for the transactions that are writing to end.
    let row = client
        .query_one(
            "SELECT lsn::text FROM pg_create_logical_replication_slot($1, 'pgoutput', $2)",
            &[&name, &temporary],
        )
        .map_err(|e| PackageError::new(format!("creating slot '{name}': {}", message(e))))?;
    parse_lsn(&row.get::<_, String>(0)).ok_or_else(|| PackageError::new("an lsn"))
}

/// How long a reader is waited for: the server lets go of the slot of a
/// process that was killed only a moment later.
const LET_GO: Duration = Duration::from_secs(5);

/// The one reader of a permanent slot holds this lock while it reads.
fn lock(client: &mut Client, name: &str) -> Result<()> {
    let until = Instant::now() + LET_GO;
    loop {
        // The lock, where the slot itself is free too.
        let free: bool = client
            .query_one(
                "SELECT CASE WHEN EXISTS (SELECT FROM pg_replication_slots \
                 WHERE slot_name = $1 AND active) THEN false \
                 ELSE pg_try_advisory_lock(hashtext('nql slot'), hashtext($1)) END",
                &[&name],
            )
            .map_err(failed)?
            .get(0);
        if free {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err(PackageError::new(format!(
                "slot '{name}' is being read by another process"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// The names of the slots that are dropped and made anew.
const OWN: &str = "nq_";

/// A permanent slot made anew: from here on. One that is there is dropped
/// where its name says it is ours.
pub fn new_slot(client: &mut Client, name: &str) -> Result<u64> {
    lock(client, name)?;
    if found(client, name)?.is_some() {
        if !name.starts_with(OWN) {
            return Err(PackageError::new(format!(
                "slot '{name}' is there already, and without a position only a slot whose name \
                 starts with '{OWN}' is dropped and made anew, as another program may read it: \
                 name the source's slot so, or, if nothing else reads '{name}', run \
                 SELECT pg_drop_replication_slot('{name}')"
            )));
        }
        client
            .execute("SELECT pg_drop_replication_slot($1)", &[&name])
            .map_err(failed)?;
    }
    create(client, name, false)
}

/// The permanent slot, to read on from `lsn`.
pub fn old_slot(client: &mut Client, name: &str, lsn: u64) -> Result<()> {
    lock(client, name)?;
    let Some(slot) = found(client, name)? else {
        return Err(PackageError::new(format!(
            "slot '{name}' is gone, so the changes since the position are lost: start again \
             without a position"
        ))
        .because(Cause::Refused));
    };
    if slot.confirmed > lsn {
        return Err(PackageError::new(format!(
            "slot '{name}' is already past the position: it was read on or made anew since"
        ))
        .because(Cause::Refused));
    }
    Ok(())
}

/// A slot that lives as long as the connection, and where it starts.
pub fn temporary_slot(client: &mut Client) -> Result<(String, u64)> {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let name = format!(
        "nq_tmp_{}_{}_{nanos}",
        std::process::id(),
        MADE.fetch_add(1, Ordering::Relaxed)
    );
    let lsn = create(client, &name, true)?;
    Ok((name, lsn))
}
