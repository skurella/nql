//! A database of one test's own, on the server `NQL_TEST_POSTGRES` names.

use nql::package::prelude::*;
use nql::types::ty::struct_element;
use postgres::{Client, NoTls};

pub struct TestDatabase {
    server: String,
    name: String,
    pub url: String,
}

impl TestDatabase {
    /// None, with a note, where no server is named.
    pub fn new(test: &str, sql: &str) -> Option<TestDatabase> {
        TestDatabase::encoded(test, "UTF8", sql)
    }

    /// `new` with the server encoding `encoding`.
    pub fn encoded(test: &str, encoding: &str, sql: &str) -> Option<TestDatabase> {
        let Ok(server) = std::env::var("NQL_TEST_POSTGRES") else {
            println!("skipped {test}: NQL_TEST_POSTGRES is not set");
            return None;
        };
        let name = format!("nql_test_{test}_{}", std::process::id());
        let mut client = Client::connect(&server, NoTls).unwrap();
        client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .unwrap();
        client
            .batch_execute(&format!(
                "CREATE DATABASE {name} TEMPLATE template0 ENCODING '{encoding}' \
                 LC_COLLATE 'C' LC_CTYPE 'C'"
            ))
            .unwrap();
        let (base, _) = server.rsplit_once('/').expect("a url with a database");
        let url = format!("{base}/{name}");
        let database = TestDatabase { server, name, url };
        database.client().batch_execute(sql).unwrap();
        Some(database)
    }

    pub fn client(&self) -> Client {
        Client::connect(&self.url, NoTls).unwrap()
    }

    #[allow(dead_code)] // not every test reads a source
    pub fn open(&self) -> Source {
        nql_postgres::package()
            .open(Options::at(&self.url), &Context::none())
            .unwrap()
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        if let Ok(mut client) = Client::connect(&self.server, NoTls) {
            let drop = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name);
            // A follower's temporary slot goes a moment after its connection,
            // and the database cannot be dropped before that.
            for _ in 0..50 {
                if client.batch_execute(&drop).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

#[allow(dead_code)] // not every test reads a table
pub fn table(database: &Source, name: &str) -> Source {
    let record = database.ty.kind.as_struct().unwrap();
    let link = record.link(name).unwrap_or_else(|| panic!("no {name}"));
    Source {
        ty: link.ty.clone(),
        reader: link.reader.clone(),
    }
}

#[allow(dead_code)] // not every test follows links
pub fn links(source: &Source) -> Vec<String> {
    let links = struct_element(&source.ty).links.as_ref().unwrap().all();
    links.iter().map(|l| l.name.clone()).collect()
}

#[allow(dead_code)] // not every test follows
pub mod follow;
#[allow(dead_code)] // not every test writes
pub mod writers;

#[allow(dead_code)] // not every test names a slot
pub fn open_with(db: &TestDatabase, options: &[(&str, &str)]) -> Source {
    let options = options
        .iter()
        .fold(Options::at(&db.url), |o, (name, value)| {
            o.with(name, *value)
        });
    nql_postgres::package()
        .open(options, &Context::none())
        .unwrap()
}
