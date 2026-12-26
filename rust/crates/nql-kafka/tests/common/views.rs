//! Sessions and places that the tests of a review share.

use std::collections::BTreeMap;

use nql::change::{apply, Held};
use nql::package::prelude::*;
use nql::session::Session;

use super::NOW;

pub fn numbers(value: &Value) -> Vec<i64> {
    let Value::List(rows) = value else {
        panic!("{value:?}")
    };
    rows.iter()
        .map(|r| match r {
            Value::Int(n) => *n,
            o => panic!("{o:?}"),
        })
        .collect()
}

pub fn session(brokers: &str, topic: &str, options: &[(&str, &str)]) -> Session {
    let mut session = Session::new().with(nql_kafka::package());
    let base = Options::at(&format!("kafka://{brokers}/{topic}"));
    let options = options.iter().fold(base, |o, (k, v)| o.with(k, *v));
    session.open("t", "kafka", options).unwrap();
    session
}

/// Follows until caught up and quiet; the value, or the error.
pub fn followed(session: &Session, query: &str) -> std::result::Result<Value, String> {
    let prepared = session.prepare(query).unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let mut value = Held::Value(Value::Null);
    let mut quiet = 0;
    loop {
        let moved = following.next(NOW).map_err(|e| e.to_string())?;
        if let Some(e) = moved.error {
            return Err(e.to_string());
        }
        match moved.change {
            Some(change) => {
                value = apply(&value, &change).unwrap();
                quiet = 0;
            }
            None if moved.caught_up => quiet += 1,
            None => {}
        }
        if quiet > 4 {
            return Ok(value.to_value());
        }
    }
}

pub fn event(before: &str, after: &str, op: &str) -> String {
    format!("{{\"before\":{before},\"after\":{after},\"op\":\"{op}\",\"ts_ms\":1}}")
}

pub const NAMES: &[(&str, &str)] = &[
    ("format", "debezium"),
    ("key", "id"),
    ("type", "struct(id: int, name: text?)"),
];

pub fn state(dir: &std::path::Path) -> Box<dyn nql::package::StateStore> {
    struct File(std::path::PathBuf, BTreeMap<(String, Vec<u8>), Vec<u8>>);
    impl nql::package::StateStore for File {
        fn load(&mut self) -> nql::package::Result<Vec<nql::maintain::Stored>> {
            let mem = MEM.lock().unwrap();
            self.1 = mem.get(&self.0).cloned().unwrap_or_default();
            Ok(self
                .1
                .iter()
                .map(|((n, k), v)| (n.clone(), k.clone(), v.clone()))
                .collect())
        }
        fn commit(&mut self, changes: Vec<nql::maintain::Entry>) -> nql::package::Result<()> {
            for c in changes {
                match c.value {
                    Some(v) => {
                        self.1.insert((c.node, c.key), v);
                    }
                    None => {
                        self.1.remove(&(c.node, c.key));
                    }
                }
            }
            MEM.lock().unwrap().insert(self.0.clone(), self.1.clone());
            Ok(())
        }
    }
    type Entries = BTreeMap<(String, Vec<u8>), Vec<u8>>;
    static MEM: std::sync::Mutex<BTreeMap<std::path::PathBuf, Entries>> =
        std::sync::Mutex::new(BTreeMap::new());
    Box::new(File(dir.to_path_buf(), BTreeMap::new()))
}

/// One run of a view kept with a state, until `quiet` steps bring nothing.
pub fn run_view(
    s: &Session,
    query: &str,
    sink: &str,
    name: &str,
) -> std::result::Result<(), String> {
    let prepared = s.prepare(query).unwrap();
    let mut keeping =
        nql::session::Keeping::new(nql_kafka::package().keep(Options::at(sink)).unwrap());
    keeping.state = Some(state(std::path::Path::new(name)));
    let mut kept = prepared
        .keep(Run::new(), keeping)
        .map_err(|e| e.to_string())?;
    let mut quiet = 0;
    while quiet < 5 {
        let moved = kept.next(NOW).map_err(|e| e.to_string())?;
        if let Some(e) = moved.error {
            return Err(e.to_string());
        }
        quiet = if moved.change.is_none() && moved.caught_up {
            quiet + 1
        } else {
            0
        };
    }
    kept.finish().map_err(|e| e.to_string())?;
    Ok(())
}

pub type Kept = std::sync::Arc<std::sync::Mutex<(Option<Held>, Option<Value>)>>;

pub struct Place(pub Kept);

impl Replica for Place {
    fn begin(&mut self, _: &Shape) -> nql::package::Result<Option<Positions>> {
        Ok(self.0.lock().unwrap().1.clone())
    }
    fn reset(&mut self, value: &Held, at: &Positions) -> nql::package::Result<()> {
        *self.0.lock().unwrap() = (Some(value.clone()), Some(at.clone()));
        Ok(())
    }
    fn apply(
        &mut self,
        change: Option<&nql::change::Change>,
        at: &Positions,
    ) -> nql::package::Result<()> {
        let mut kept = self.0.lock().unwrap();
        if let Some(change) = change {
            kept.0 = Some(apply(kept.0.as_ref().unwrap(), change).unwrap())
        }
        kept.1 = Some(at.clone());
        Ok(())
    }
    fn finish(&mut self) -> nql::package::Result<Written> {
        Ok(Written { rows: 0, to: None })
    }
}
