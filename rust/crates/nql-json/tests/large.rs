//! `cargo test --release -p nql-json --test large -- --ignored --nocapture`

use std::io::Write;
use std::time::Instant;

use nql::package::prelude::*;

/// A line of `/proc/self/status`, in MB.
fn memory(line: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let value = status.lines().find(|l| l.starts_with(line)).unwrap();
    value
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        / 1024
}

fn stream(path: &str, options: Options) -> u64 {
    let start = Instant::now();
    let source = nql_json::package()
        .open(
            options.with("location", path),
            &Context::new(&|_| Ok(row_type())),
        )
        .unwrap();
    let mut rows = 0;
    let batches = source
        .reader
        .read(&[Vec::new()], &Default::default(), &Run::new());
    for batch in batches.unwrap() {
        rows += batch.unwrap().len() as u64;
    }
    let size = std::fs::metadata(path).unwrap().len() as f64 / 1e6;
    let seconds = start.elapsed().as_secs_f64();
    println!("{rows} rows, {:.0} MB/s", size / seconds);
    rows
}

fn row_type() -> NqlType {
    let int = primitive(&PrimitiveType::new("int"));
    let text = primitive(&PrimitiveType::new("text"));
    let float = primitive(&PrimitiveType::new("float"));
    NqlType::structure(
        vec![
            field("id", int),
            field("name", text.clone()),
            field("score", float),
            field("tags", list(text)),
        ],
        false,
    )
}

#[test]
#[ignore = "writes 200 MB and measures"]
fn a_large_file_in_constant_memory() {
    let path = std::env::temp_dir().join(format!("nql-json-large-{}.ndjson", std::process::id()));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let (mut written, mut count) = (0, 0u64);
    while written < 200_000_000 {
        let line = format!(
            "{{\"id\":{count},\"name\":\"user number {count}\",\"score\":{}.5,\
             \"tags\":[\"a\",\"b\"],\"nested\":{{\"ok\":true,\"n\":null}}}}\n",
            count % 1000
        );
        out.write_all(line.as_bytes()).unwrap();
        written += line.len();
        count += 1;
    }
    drop(out);
    let path_text = path.to_str().unwrap();
    let before = memory("VmRSS");
    for (label, options) in [
        ("dynamic", Options::new()),
        ("typed", Options::new().with("type", "row")),
        ("inferred (two passes)", Options::new().with("infer", true)),
    ] {
        print!("{label}: ");
        assert_eq!(stream(path_text, options), count);
        println!(
            "  peak {} MB, {} MB before reading",
            memory("VmHWM"),
            before
        );
    }
    assert!(memory("VmHWM") < before + 60);

    // Yardstick: serde_json building its own values from the same lines.
    let start = Instant::now();
    let text =
        std::io::BufRead::lines(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
    let mut rows = 0;
    for line in text {
        let value: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        rows += u64::from(value.is_object());
    }
    assert_eq!(rows, count);
    let rate = written as f64 / 1e6 / start.elapsed().as_secs_f64();
    println!("serde_json::Value, for comparison: {rate:.0} MB/s");

    // Writing.
    let source = nql_json::package()
        .open(Options::at(path_text), &Context::new(&|_| Ok(row_type())))
        .unwrap();
    let out = path.with_extension("out.ndjson");
    let mut writer = nql_json::package()
        .create(Options::at(out.to_str().unwrap()))
        .unwrap();
    writer.begin(&source.ty).unwrap();
    let mut spent = 0.0;
    let batches = source
        .reader
        .read(&[Vec::new()], &Default::default(), &Run::new());
    for batch in batches.unwrap() {
        let batch = batch.unwrap().into_rows();
        let start = Instant::now();
        writer.write(batch).unwrap();
        spent += start.elapsed().as_secs_f64();
    }
    writer.finish().unwrap();
    let size = std::fs::metadata(&out).unwrap().len() as f64 / 1e6;
    println!("writing: {:.0} MB/s", size / spent);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(out).unwrap();
}
