"""Runs queries (catalog, query) through Python with the oracle and Rust; prints buckets."""
import json, sys, tempfile
from pathlib import Path
from tools import parse_diff, rust_diff, querydiff
parse_diff.RUST_BIN = Path("/tmp/claude-0/s/013218108222/scratchpad/rv/target/release/nql-conformance")

def run(queries, show=True):
    d = Path(tempfile.mkdtemp(dir="/tmp/claude-0/s/013218108222/scratchpad/rv/out"))
    rows = rust_diff.run_python(queries)
    rust = rust_diff.run_rust(queries, d)
    buckets = rust_diff.compare(rows, rust)
    if show:
        for key, items in buckets.items():
            for it in items:
                print(f"[{key}] flags={it['flags']} {it['catalog']}: {it['query']!r}")
                print("    py:", querydiff.short(it['python']))
                print("    rs:", querydiff.short(it['rust']))
    return buckets

if __name__ == "__main__":
    MAX = "9223372036854775807"
    MIN = f"(-{MAX} - 1)"
    qs = [l.rstrip("\n").replace("MAX", MAX).replace("MIN", MIN) for l in open(sys.argv[1]) if l.strip()]
    run([("casts", q) for q in qs])
