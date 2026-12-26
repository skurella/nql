//! A place a test keeps tables in: an SQLite file or a Postgres database of its
//! own.

use std::collections::BTreeMap;
use std::path::PathBuf;

use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::ty::struct_element;
use nql_sql::json_value;
use postgres::{Client, NoTls};

/// Where tables are kept: a file, or a database of the test's own.
pub struct Db {
    pub location: String,
    /// The server and the database's name, to drop it.
    pub postgres: Option<(String, String)>,
}

impl Db {
    pub fn sqlite(test: &str) -> Db {
        let path: PathBuf =
            std::env::temp_dir().join(format!("nql-replica-{test}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Db {
            location: path.display().to_string(),
            postgres: None,
        }
    }

    pub fn postgres(test: &str) -> Option<Db> {
        let server = std::env::var("NQL_TEST_POSTGRES").ok()?;
        let name = format!("nql_replica_{test}_{}", std::process::id());
        let mut client = Client::connect(&server, NoTls).unwrap();
        client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .unwrap();
        client
            .batch_execute(&format!("CREATE DATABASE {name} TEMPLATE template0"))
            .unwrap();
        let (base, _) = server.rsplit_once('/').unwrap();
        Some(Db {
            location: format!("{base}/{name}"),
            postgres: Some((server, name)),
        })
    }

    pub fn both(test: &str) -> Vec<Db> {
        let mut found = vec![Db::sqlite(test)];
        found.extend(Db::postgres(test));
        found
    }

    pub fn package(&self) -> Box<dyn Package> {
        match self.postgres {
            Some(_) => Box::new(nql_postgres::package()),
            None => Box::new(nql_sqlite::package()),
        }
    }

    pub fn replica(&self, table: &str, options: &[(&str, serde_json::Value)]) -> Box<dyn Replica> {
        let all = Options::at(&self.location).with("table", table);
        let all = options
            .iter()
            .fold(all, |all, (name, value)| all.with(name, value.clone()));
        self.package().keep(all).unwrap()
    }

    #[allow(dead_code)] // not every test writes SQL
    pub fn execute(&self, sql: &str) {
        match self.postgres {
            Some(_) => Client::connect(&self.location, NoTls)
                .unwrap()
                .batch_execute(sql)
                .unwrap(),
            None => rusqlite::Connection::open(&self.location)
                .unwrap()
                .execute_batch(sql)
                .unwrap(),
        }
    }

    /// The names of the columns and the rows of a table, as the package reads
    /// them.
    pub fn rows(&self, table: &str) -> (Vec<String>, Vec<Vec<Value>>) {
        let database = self
            .package()
            .open(Options::at(&self.location), &Context::none())
            .unwrap();
        let link = database.ty.kind.as_struct().unwrap().link(table).unwrap();
        let source = Source {
            ty: link.ty.clone(),
            reader: link.reader.clone(),
        };
        let fields = &struct_element(&source.ty).fields;
        let names = fields.iter().map(|f| f.name.clone()).collect();
        let rows = read(&source).unwrap().into_iter().map(|row| match row {
            Value::Struct(values) => values,
            other => panic!("{other:?} is not a row"),
        });
        (names, rows.collect())
    }

    /// The rows by their ids: of a keyed table, what its key columns give.
    pub fn kept(&self, table: &str) -> BTreeMap<Vec<u8>, Vec<Value>> {
        let (names, rows) = self.rows(table);
        let Some(id) = names.iter().position(|n| n == "nq_id") else {
            // The state's rows are named by two columns.
            let keys: &[&str] = match names.iter().any(|n| n == "id") {
                true => &["id"],
                false => &["node", "key"],
            };
            let place = |key: &&str| names.iter().position(|n| n == key).expect("a key");
            let places: Vec<usize> = keys.iter().map(place).collect();
            let by_key = |row: Vec<Value>| {
                let parts: Vec<&Value> = places.iter().map(|&place| &row[place]).collect();
                (nql::change::Key::of(&parts).as_bytes().to_vec(), row)
            };
            return rows.into_iter().map(by_key).collect();
        };
        rows.into_iter()
            .map(|mut row| match row.remove(id) {
                Value::Bytes(bytes) => (bytes.to_vec(), row),
                other => panic!("{other:?} is not an id"),
            })
            .collect()
    }

    #[allow(dead_code)] // not every test reads positions
    pub fn positions(&self, table: &str) -> Value {
        let (_, rows) = self.rows("nq_positions");
        let row = rows
            .into_iter()
            .find(|r| r[0] == Value::Text(table.into()))
            .expect("positions of the table");
        let Value::Text(at) = &row[2] else {
            panic!("a text");
        };
        json_value(at.as_bytes()).unwrap()
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        match &self.postgres {
            Some((server, name)) => {
                if let Ok(mut client) = Client::connect(server, NoTls) {
                    let drop = format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)");
                    let _ = client.batch_execute(&drop);
                }
            }
            None => {
                let _ = std::fs::remove_file(&self.location);
            }
        }
    }
}
