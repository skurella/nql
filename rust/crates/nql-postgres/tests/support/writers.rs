//! Writers of random transactions, some rolled back or in savepoints, over
//! the shop of `follow.rs`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::TestDatabase;

/// A random number below `n`.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % n
    }
}

/// One transaction of random statements, some rolled back or in savepoints.
fn transaction(random: &mut Random) -> String {
    let mut sql = "BEGIN;".to_string();
    for _ in 0..random.below(5) + 1 {
        let id = random.below(60) + 1;
        let other = random.below(60) + 1;
        let big = match random.below(4) {
            0 => format!("repeat('{}', 5000)", random.below(10)),
            1 => "NULL".to_string(),
            _ => format!("'n{}'", random.below(10)),
        };
        let table = if random.below(2) == 0 {
            "users"
        } else {
            "orders"
        };
        let statement = match random.below(12) {
            0..=2 if table == "users" => {
                format!("INSERT INTO users VALUES ({id}, 'new', {big}) ON CONFLICT DO NOTHING")
            }
            0..=2 => format!(
                "INSERT INTO orders VALUES ({id}, {other}, {id}.25, {big}) ON CONFLICT DO NOTHING"
            ),
            3 => format!("UPDATE {table} SET note = {big} WHERE id = {id}"),
            // The large note stays as it was.
            4 if table == "users" => format!("UPDATE users SET name = 'r{other}' WHERE id = {id}"),
            4 => format!("UPDATE orders SET total = {other} WHERE id = {id}"),
            5 => format!(
                "UPDATE {table} SET id = {other} WHERE id = {id} \
                 AND NOT EXISTS (SELECT FROM {table} WHERE id = {other})"
            ),
            6 => format!("DELETE FROM {table} WHERE id = {id}"),
            7 => format!("INSERT INTO tags VALUES ('w{}', {})", id % 4, other % 3),
            8 => format!(
                "DELETE FROM tags WHERE word = 'w{}' AND n = {}",
                id % 4,
                other % 3
            ),
            9 => format!("UPDATE tags SET n = n + 1 WHERE word = 'w{}'", id % 4),
            10 => "SAVEPOINT s; DELETE FROM users WHERE id % 7 = 0; ROLLBACK TO s".to_string(),
            _ if random.below(30) == 0 => "TRUNCATE tags".to_string(),
            _ => "SELECT pg_sleep(0.01)".to_string(),
        };
        sql.push_str(&statement);
        sql.push(';');
    }
    let end = if random.below(10) == 0 {
        "ROLLBACK"
    } else {
        "COMMIT"
    };
    sql.push_str(end);
    sql
}

pub struct Writers {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<u32>>,
}

impl Writers {
    pub fn start(db: &TestDatabase, seed: u64) -> Writers {
        let stop = Arc::new(AtomicBool::new(false));
        let threads = (0..6)
            .map(|n| {
                let mut client = db.client();
                let stop = stop.clone();
                std::thread::spawn(move || {
                    let mut random = Random(seed * 31 + n);
                    let mut done = 0;
                    while !stop.load(Ordering::Relaxed) {
                        // Writers conflict: a key taken, a deadlock.
                        match client.batch_execute(&transaction(&mut random)) {
                            Ok(()) => done += 1,
                            Err(_) => client.batch_execute("ROLLBACK").unwrap(),
                        }
                    }
                    done
                })
            })
            .collect();
        Writers { stop, threads }
    }

    pub fn stop(self) -> u32 {
        self.stop.store(true, Ordering::Relaxed);
        self.threads.into_iter().map(|t| t.join().unwrap()).sum()
    }
}
