//! What SQLite is asked to do gives what NQL gives in memory.

#[path = "../../nql-sql/tests/support/reference.rs"]
mod reference;

use nql::package::prelude::*;

const TEXTS: [&str; 22] = [
    "",
    "a",
    "A",
    "ab",
    "b",
    "Z",
    "ä",
    "Ä",
    "é",
    "e\u{301}",
    "ß",
    "😀",
    "\u{ffff}",
    "\u{10000}",
    "a ",
    "%",
    "_",
    "'; drop table s; --",
    "10",
    "2024",
    "2024-01-05",
    "a\0b",
];

struct Random(u64);

impl Random {
    fn of(&mut self, items: &[&str]) -> String {
        items[self.next(items.len())].to_string()
    }

    fn text(&mut self) -> String {
        let text = TEXTS[self.next(TEXTS.len())];
        match text.split_once('\0') {
            Some((a, b)) => format!("'{a}' || char(0) || '{b}'"),
            None => format!("'{}'", text.replace('\'', "''")),
        }
    }

    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const INTS: [&str; 10] = [
    "0",
    "1",
    "-1",
    "2",
    "41",
    "9007199254740992",
    "9007199254740993",
    "9223372036854775807",
    "-9223372036854775808",
    "NULL",
];
const REALS: [&str; 10] = [
    "0.0", "-0.0", "0.1", "1.5", "-1.0", "2.0", "9e999", "-9e999", "1e300", "NULL",
];
const GROUPS: [&str; 5] = ["1", "2", "3", "4", "NULL"];
const BYTES: [&str; 6] = ["x''", "x'00'", "x'61'", "x'6100'", "x'ff'", "NULL"];

/// A table of `rows` rows; `wrong` puts values of other kinds into some.
fn insert(random: &mut Random, table: &str, loose: bool, wrong: bool, rows: usize) -> String {
    let mut sql = String::new();
    for id in 1..=rows {
        let odd = |random: &mut Random, value: String| {
            if wrong && random.next(12) == 0 {
                random.of(&[
                    "'text'",
                    "x'01'",
                    "2.5",
                    "7",
                    "'9'",
                    "1e300",
                    "CAST(x'ff' AS TEXT)",
                    "CAST(x'61ff' AS TEXT)",
                ])
            } else {
                value
            }
        };
        let grp = random.of(&GROUPS);
        let i = random.of(&INTS);
        let i = odd(random, i);
        let f = random.of(&REALS);
        let f = odd(random, f);
        let t = random.text();
        let tn = if random.next(5) == 0 {
            "NULL".to_string()
        } else {
            random.text()
        };
        let tn = odd(random, tn);
        let ci = random.text();
        let by = random.of(&BYTES);
        let by = odd(random, by);
        let mut values = vec![id.to_string(), grp, i, f, t, tn, ci, by];
        if loose {
            let n = random.of(&[
                "0",
                "1",
                "2",
                "-1",
                "0.1",
                "1.5",
                "12.5",
                "100",
                "1e-3",
                "1e20",
                "-1e20",
                "1e-30",
                "9007199254740993",
                "1152921504606846999",
                "NULL",
            ]);
            values.push(odd(random, n));
            let b = random.of(&["0", "1", "NULL"]);
            values.push(odd(random, b));
            let d = random.of(&["'2024-01-05'", "'2023-12-31'", "'1969-07-20'", "NULL"]);
            let d = if wrong && random.next(6) == 0 {
                random.of(&[
                    "'2024-01-05 10:00'",
                    "'2023-02-30'",
                    "'now'",
                    "2024",
                    "2460000.5",
                ])
            } else {
                odd(random, d)
            };
            values.push(d);
            let at = random.of(&[
                "'2024-01-05 00:00:00'",
                "'2024-01-05T00:00:00'",
                "'2024-01-05 10:30:00'",
                "'2023-12-31T23:59:59'",
                "'2024-01-05 10:30'",
                "'2024-01-05'",
                "'2024-01-05T10:30:00Z'",
                "'2024-01-05 10:30:00.25'",
                "'2024-01-05 12:30:00+02:00'",
                "NULL",
            ]);
            let at = if wrong && random.next(6) == 0 {
                random.of(&[
                    "'2023-02-30 10:00:00'",
                    "'now'",
                    "'soon'",
                    "1700000000",
                    "2460000.5",
                ])
            } else {
                at
            };
            values.push(at);
            let m = random.of(&["0", "1.5", "18.5", "32", "0.125", "1e20", "NULL"]);
            values.push(odd(random, m));
            let s = random.text();
            values.push(odd(random, s));
        }
        sql.push_str(&format!(
            "INSERT INTO {table} VALUES ({});\n",
            values.join(", ")
        ));
    }
    sql
}

/// Rows of `keyed` and `heap`, not in the order of their keys.
fn small(random: &mut Random) -> String {
    let mut sql = String::new();
    for i in 0..40 {
        let id = (i * 23) % 40;
        for table in ["keyed", "heap"] {
            let (grp, t) = (random.of(&GROUPS), random.text());
            sql.push_str(&format!("INSERT INTO {table} VALUES ({id}, {grp}, {t});\n"));
        }
    }
    sql
}

#[test]
fn sqlite_agrees_with_memory() {
    let path = std::env::temp_dir().join(format!("nql-{}-differential.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut random = Random(0x5eed);
    let strict = "(id INTEGER PRIMARY KEY, grp INTEGER, i INTEGER, f REAL, t TEXT NOT NULL, \
                  tn TEXT, ci TEXT COLLATE NOCASE, by BLOB) STRICT";
    let loose = "(id INTEGER PRIMARY KEY, grp INTEGER, i INTEGER, f REAL, t VARCHAR(9) NOT NULL, \
                 tn TEXT, ci TEXT COLLATE NOCASE, by BLOB, n NUMERIC, b BOOLEAN, d DATE, at DATETIME, m NUMERIC(10,2), s STRING)";
    let sql = format!(
        "CREATE TABLE strict {strict};\nCREATE TABLE clean {loose};\nCREATE TABLE messy {loose};\n\
         CREATE INDEX clean_grp ON clean (grp);\n\
         CREATE INDEX clean_cover ON clean (i, f, t, tn, grp);\n\
         CREATE INDEX messy_cover ON messy (t, grp, i);\n\
         CREATE INDEX strict_cover ON strict (t, grp, tn);\n\
         CREATE TABLE keyed (id INTEGER NOT NULL, grp INTEGER, t TEXT NOT NULL, \
         PRIMARY KEY (t, id)) WITHOUT ROWID;\n\
         CREATE TABLE heap (id INTEGER, grp INTEGER, t TEXT);\n\
         CREATE INDEX heap_t ON heap (t, grp, id);\n{}{}{}{}",
        insert(&mut random, "strict", false, false, 60),
        insert(&mut random, "clean", true, false, 60),
        insert(&mut random, "messy", true, true, 60),
        small(&mut random),
    );
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&sql)
        .unwrap();
    let database = nql_sqlite::package()
        .open(Options::at(path.to_str().unwrap()), &Context::none())
        .unwrap();
    for (name, seed) in [("strict", 1), ("clean", 2), ("messy", 3)] {
        let link = database.ty.kind.as_struct().unwrap().link(name).unwrap();
        let table = Source {
            ty: link.ty.clone(),
            reader: link.reader.clone(),
        };
        let tally = reference::run(
            &table,
            &["grp", "t", "i", "id", "d", "at", "b"],
            seed * 7919,
            4000,
        );
        assert!(tally.exactly > 500, "{name}: {tally:?}");
        assert!(tally.aggregates > 50, "{name}: {tally:?}");
        assert!(tally.keyed > 200, "{name}: {tally:?}");
    }
    for (name, seed) in [("keyed", 4), ("heap", 5)] {
        let link = database.ty.kind.as_struct().unwrap().link(name).unwrap();
        let table = Source {
            ty: link.ty.clone(),
            reader: link.reader.clone(),
        };
        let tally = reference::run(&table, &["grp", "t", "id"], seed * 7919, 2000);
        assert!(tally.exactly > 200, "{name}: {tally:?}");
    }
    let _ = std::fs::remove_file(&path);
}
