//! What Postgres is asked to do gives what NQL gives in memory.

mod support;

#[path = "../../nql-sql/tests/support/reference.rs"]
mod reference;

use support::{table, TestDatabase};

struct Random(u64);

impl Random {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const TEXTS: &[&str] = &[
    "''",
    "'a'",
    "'A'",
    "'ab'",
    "'b'",
    "'Z'",
    "'ä'",
    "'Ä'",
    "'é'",
    "U&'e\\0301'",
    "'ß'",
    "'😀'",
    "U&'\\FFFF'",
    "U&'\\+010000'",
    "'a '",
    "'%'",
    "'_'",
    "E'\\\\'",
    "'''; drop table s; --'",
    "'10'",
    "'2024'",
    "'c-d'",
    "'cd'",
];

/// Each column, its type, and the literals its values are of.
const COLUMNS: &[(&str, &str, &[&str])] = &[
    ("grp", "int4", &["1", "2", "3", "4", "NULL"]),
    ("i2", "int2", &["0", "1", "-1", "32767", "-32768", "NULL"]),
    (
        "i4",
        "int4 NOT NULL",
        &["0", "1", "-1", "41", "2147483647", "-2147483648"],
    ),
    (
        "i8",
        "int8",
        &[
            "0",
            "1",
            "9007199254740992",
            "9007199254740993",
            "9223372036854775807",
            "-9223372036854775808",
            "NULL",
        ],
    ),
    (
        "n",
        "numeric",
        &[
            "0",
            "0.1",
            "1.50",
            "-1",
            "12345678901234567890.123456789",
            "99999999999999999999999999999999999999",
            "-99999999999999999999999999999999999999",
            "1e-38",
            "NULL",
        ],
    ),
    (
        "n2",
        "numeric(10,2)",
        &["0", "0.10", "1.50", "2", "-1", "NULL"],
    ),
    (
        "f4",
        "float4",
        &[
            "0",
            "-0.0",
            "0.1",
            "1.5",
            "'NaN'",
            "'Infinity'",
            "'-Infinity'",
            "NULL",
        ],
    ),
    (
        "f8",
        "float8",
        &[
            "0",
            "-0.0",
            "0.1",
            "1.5",
            "2",
            "9007199254740992",
            "1e300",
            "'NaN'",
            "'Infinity'",
            "'-Infinity'",
            "NULL",
        ],
    ),
    ("t", "text NOT NULL", TEXTS),
    ("tn", "text", TEXTS),
    ("vc", "varchar(30) COLLATE \"en-x-icu\"", TEXTS),
    ("ci", "text COLLATE nocase", TEXTS),
    ("c", "char(3)", &["'a'", "'ab'", "'b  '", "NULL"]),
    ("b", "bool", &["true", "false", "NULL"]),
    (
        "by",
        "bytea",
        &[
            "'\\x'",
            "'\\x00'",
            "'\\x61'",
            "'\\x6100'",
            "'\\xff'",
            "NULL",
        ],
    ),
    (
        "d",
        "date",
        &["'2024-01-05'", "'2023-12-31'", "'1969-07-20'", "NULL"],
    ),
    (
        "ts",
        "timestamp",
        &[
            "'2024-01-05 00:00'",
            "'2023-12-31 23:59:59.999999'",
            "'1969-07-20 20:17:40'",
            "NULL",
        ],
    ),
    (
        "tz",
        "timestamptz",
        &["'2024-01-05 00:00Z'", "'2024-01-05 01:00+02'", "NULL"],
    ),
    (
        "u",
        "uuid",
        &[
            "'00000000-0000-0000-0000-000000000000'",
            "'12345678-9abc-def0-1234-56789abcdef0'",
            "'ffffffff-ffff-ffff-ffff-ffffffffffff'",
            "NULL",
        ],
    ),
    (
        "tm",
        "time",
        &["'00:00'", "'00:00:00.5'", "'13:14:15'", "NULL"],
    ),
    (
        "iv",
        "interval",
        &["'1 day'", "'24 hours'", "'1 month'", "NULL"],
    ),
    ("m", "mood", &["'sad'", "'happy'", "'Ok'", "NULL"]),
];

/// What makes a stored value an error value.
const WRONG: &[(&str, &str)] = &[
    ("n", "'NaN'"),
    ("n", "'Infinity'"),
    ("n", "1e39"),
    ("n", "1e38"),
    ("n", "1e-39"),
    ("n2", "'NaN'"),
    ("d", "'infinity'"),
    ("ts", "'-infinity'"),
    ("tz", "'infinity'"),
];

fn table_sql(random: &mut Random, name: &str, wrong: bool, rows: usize) -> String {
    let columns: Vec<String> = COLUMNS
        .iter()
        .map(|(name, ty, _)| format!("\"{name}\" {ty}"))
        .collect();
    let mut sql = format!(
        "CREATE TABLE {name} (id int4 PRIMARY KEY, {});\nCREATE INDEX ON {name} (grp);\n",
        columns.join(", ")
    );
    for id in 1..=rows {
        let values: Vec<String> = COLUMNS
            .iter()
            .map(|(column, _, literals)| {
                let odd: Vec<&str> = WRONG
                    .iter()
                    .filter(|w| w.0 == *column)
                    .map(|w| w.1)
                    .collect();
                if wrong && !odd.is_empty() && random.next(15) == 0 {
                    odd[random.next(odd.len())].to_string()
                } else {
                    literals[random.next(literals.len())].to_string()
                }
            })
            .collect();
        sql.push_str(&format!(
            "INSERT INTO {name} VALUES ({id}, {});\n",
            values.join(", ")
        ));
    }
    // Rows move to the end of the table as they are written again.
    for id in (1..=rows).filter(|id| id % 7 < 3) {
        sql.push_str(&format!("UPDATE {name} SET grp = grp WHERE id = {id};\n"));
    }
    sql.push_str(&format!(
        "CREATE INDEX ON {name} (t, grp, id);\nCREATE INDEX ON {name} (i4, t);\n"
    ));
    sql
}

/// A table without a key, read in the order its rows lie in.
fn heap_sql(random: &mut Random) -> String {
    let mut sql = String::from(
        "CREATE TABLE heap (id int4, grp int4, t text, m mood);\nCREATE INDEX ON heap (t, m);\n",
    );
    for i in 0..40 {
        let id = (i * 23) % 40;
        let grp = random.next(4);
        let t = TEXTS[random.next(TEXTS.len())];
        let m = ["'sad'", "'happy'", "'Ok'", "NULL"][random.next(4)];
        sql.push_str(&format!(
            "INSERT INTO heap VALUES ({id}, {grp}, {t}, {m});\n"
        ));
    }
    sql.push_str("UPDATE heap SET grp = grp WHERE id % 3 = 0;\n");
    sql
}

#[test]
fn postgres_agrees_with_memory() {
    let mut random = Random(0x5eed);
    let sql = format!(
        "CREATE COLLATION nocase (provider = icu, locale = 'und-u-ks-level2', \
         deterministic = false);\nCREATE TYPE mood AS ENUM ('sad', 'happy', 'Ok');\n{}{}{}",
        table_sql(&mut random, "clean", false, 60),
        table_sql(&mut random, "messy", true, 60),
        heap_sql(&mut random),
    );
    let Some(db) = TestDatabase::new("differential", &sql) else {
        return;
    };
    let database = db.open();
    for (name, seed) in [("clean", 1), ("messy", 2)] {
        let by = [
            "grp", "i4", "i8", "n", "t", "tn", "vc", "ci", "d", "ts", "tz", "u", "m", "tm", "iv",
            "by", "b",
        ];
        let tally = reference::run(&table(&database, name), &by, seed * 7919, 4000);
        assert!(tally.exactly > 800, "{name}: {tally:?}");
        assert!(tally.aggregates > 100, "{name}: {tally:?}");
        assert!(tally.keyed > 200, "{name}: {tally:?}");
    }
    let tally = reference::run(&table(&database, "heap"), &["grp", "t", "m"], 7919, 3000);
    assert!(tally.ordered > 200, "{tally:?}");
}
