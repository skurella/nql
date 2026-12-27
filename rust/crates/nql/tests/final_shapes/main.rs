//! Final rows, of queries made at random and of those reviews found wrong:
//! every row given is final, and none is given later than claimed.
//!
//! Each query is driven step by step (`by_step`), and fewer are followed
//! through, saved and started again (`followed`).
//!
//! `NQL_Q` runs one query, `NQL_GEN` sets how many are generated and
//! `NQL_SEEDS` how many logs each gets; `NQL_SHAPES` and `NQL_SHAPE` are those
//! of `followed`.

mod by_step;
mod followed;
mod queries;

use std::panic::{catch_unwind, AssertUnwindSafe};

use by_step::{arrives, run, takes_bounds, Did, How, Rng, ARRIVAL};

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

/// What `query` came to over `seeds`; None: refused of every kind of log.
/// Which logs it is accepted of can differ with how many partitions they have:
/// of one, rows may be final as they come.
fn tried(query: &str, seeds: std::ops::Range<u64>) -> Result<Option<Did>, String> {
    let mut total = Did::default();
    let mut accepted = false;
    let mut add = |did: Did| {
        total.rows += did.rows;
        total.early += did.early;
        total.errors += did.errors;
    };
    let said = |ran: std::thread::Result<Result<Did, String>>| {
        ran.unwrap_or_else(|e| {
            let what = e.downcast_ref::<String>().cloned();
            let what = what.or(e.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(format!("{query}\n  panics: {}", what.unwrap_or_default()))
        })
    };
    for seed in seeds.clone() {
        let how = How {
            steps: 12,
            futures: 2,
            load: seed % 3 == 0,
            check: true,
        };
        match said(catch_unwind(AssertUnwindSafe(|| run(query, seed, &how)))) {
            Ok(did) => {
                accepted = true;
                add(did);
            }
            Err(e) if e.starts_with("refused") || e.starts_with("build") => {
                if std::env::var("NQL_REFUSED").is_ok() && e != ARRIVAL {
                    println!("{e}");
                }
            }
            Err(e) => return Err(e),
        }
    }
    match said(catch_unwind(AssertUnwindSafe(|| arrives(query, seeds)))) {
        Ok(did) => {
            accepted = true;
            add(did);
        }
        Err(e) if e.starts_with("refused") || e.starts_with("build") => {}
        Err(e) => return Err(e),
    }
    Ok(accepted.then_some(total))
}

#[test]
fn every_row_given_is_final_and_none_is_late() {
    if let Some(seed) = number("NQL_SHAPE") {
        followed::followed(seed..seed + 1, true);
        return;
    }
    let seeds = 1..number("NQL_SEEDS").unwrap_or(4) + 1;
    let mut rng = Rng::new(number("NQL_GSEED").unwrap_or(1));
    let queries: Vec<String> = match std::env::var("NQL_Q") {
        Ok(query) => vec![query],
        Err(_) => {
            let made = number("NQL_GEN").unwrap_or(100);
            for query in queries::WITHIN {
                assert!(takes_bounds(query), "no `within`: {query}");
            }
            let reviewed = queries::WITHIN.iter().chain(queries::REVIEWED);
            reviewed
                .map(|q| q.to_string())
                .chain((0..made).map(|_| queries::generated(&mut rng)))
                .collect()
        }
    };

    let (mut held, mut refused, mut rows, mut early, mut errors) = (0, 0, 0, 0, 0);
    let mut failures = Vec::new();
    for query in &queries {
        if std::env::var("NQL_SAY").is_ok() {
            println!("at {query}");
        }
        match tried(query, seeds.clone()) {
            Ok(Some(did)) => {
                held += 1;
                rows += did.rows;
                early += did.early;
                errors += did.errors;
            }
            Ok(None) => {
                if std::env::var("NQL_REFUSED").is_ok() {
                    println!("refused: {query}");
                }
                refused += 1;
            }
            Err(failure) => failures.push(failure),
        }
    }
    println!(
        "{held} accepted and right, {} failed, {refused} refused; {rows} rows, {early} before the end, {errors} left out for errors",
        failures.len()
    );
    for failure in failures.iter().take(8) {
        println!("{}", failure.chars().take(900).collect::<String>());
    }
    assert!(failures.is_empty());
    if std::env::var("NQL_Q").is_err() {
        assert!(held > queries.len() / 3);
        followed::followed(1..number("NQL_SHAPES").unwrap_or(60) + 1, false);
    }
}
