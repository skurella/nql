//! The demo of `examples/streaming/live`: a view over Postgres and a stream
//! together, kept current; its changes sent to a second `nq` that holds the
//! same result; both killed with SIGKILL while a writer goes on. Prints an
//! account as it goes (`--nocapture`). Runs where `NQL_TEST_POSTGRES` and
//! `NQL_TEST_KAFKA` name servers.

mod check;
mod latency;
mod setup;
mod writer;

use std::thread;
use std::time::{Duration, Instant};

use latency::Latency;
use setup::{Demo, Which};
use writer::{Rng, Writer};

/// How long the writer writes.
const WRITING: Duration = Duration::from_secs(24);
/// From one commit to the next.
const PACE: Duration = Duration::from_millis(100);

#[test]
fn a_view_sent_to_a_second_process_survives_both_being_killed() {
    let servers = (
        std::env::var("NQL_TEST_POSTGRES"),
        std::env::var("NQL_TEST_KAFKA"),
    );
    let (Ok(postgres), Ok(kafka)) = servers else {
        println!("skipped: NQL_TEST_POSTGRES and NQL_TEST_KAFKA are not both set");
        return;
    };
    let seed = std::env::var("LIVE_SEED").ok().and_then(|s| s.parse().ok());
    let seed = seed.unwrap_or_else(|| u64::from(std::process::id()) * 2_654_435_761 + 1);
    let demo = Demo::new(&postgres, &kafka);
    let mut rng = Rng(seed);
    let mut writer = Writer::new(&demo);
    writer.fill(&mut rng);

    // `here` first: `there` reads the topic it makes.
    let started = Instant::now();
    let mut here = demo.start(Which::Here);
    here.up_to_date();
    let mut there = demo.start(Which::There);
    there.up_to_date();
    println!(
        "\n`here` keeps the view over Postgres and Kafka, `there` follows its topic of changes; \
         both up in {:.1} s (seed {seed}).\n",
        started.elapsed().as_secs_f64()
    );

    // The writer writes; now and then one of the two is killed.
    let latency = Latency::watch(demo.there.join("there.db"));
    let started = Instant::now();
    let seconds = |at: Instant| at.duration_since(started).as_secs_f64();
    let mut next_kill = started + Duration::from_millis(3000);
    let mut next_report = started + Duration::from_secs(2);
    let mut killed = [0u32; 2];
    while started.elapsed() < WRITING {
        let began = Instant::now();
        writer.clicks(&mut rng);
        let seq = writer.commit(&mut rng);
        latency.committed(seq);

        if Instant::now() > next_kill {
            // At random, but each of the two at least once.
            let which = match (killed, rng.below(2)) {
                ([_, 0], _) if killed[0] >= 2 => 1,
                ([0, _], _) if killed[1] >= 2 => 0,
                (_, random) => random as usize,
            };
            killed[which] += 1;
            let (name, child) = match which {
                0 => ("here", &mut here),
                _ => ("there", &mut there),
            };
            child.kill();
            latency.killed();
            *child = demo.start(child.which);
            println!("{:5.1} s  SIGKILL `{name}`, started again", seconds(began));
            next_kill = Instant::now() + Duration::from_millis(2500 + rng.below(1500));
        }
        if Instant::now() > next_report {
            println!(
                "{:5.1} s  {} | {}",
                seconds(Instant::now()),
                writer.done(),
                latency.so_far()
            );
            next_report += Duration::from_secs(4);
        }
        thread::sleep(PACE.saturating_sub(began.elapsed()));
    }
    println!(
        "{:5.1} s  the writer stops: {}",
        seconds(Instant::now()),
        writer.done()
    );

    // Both settle on what one run over the final data gives.
    let waited = Instant::now();
    let expected = check::settle(&demo, &[&here, &there]);
    println!(
        "{:5.1} s  settled {:.1} s after the last write",
        seconds(Instant::now()),
        waited.elapsed().as_secs_f64()
    );
    here.still_running();
    there.still_running();
    here.kill();
    there.kill();
    latency.report();
    check::writer_saw(&writer, &expected);
    check::alerts(&demo, &expected);
    check::topic(&demo);
    check::status(&demo);
}
