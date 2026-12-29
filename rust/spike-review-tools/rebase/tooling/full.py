"""rust_diff's run with the scratch binary and output dir; optionally an emulating oracle."""
import sys, json
from pathlib import Path
from tools import parse_diff, rust_diff, querydiff
S = Path("/tmp/claude-0/s/013218108222/scratchpad/rv")
parse_diff.RUST_BIN = S / "target/release/nql-conformance"
rust_diff.OUT_DIR = S / "out" / ("emu" if "--emulate" in sys.argv else "std")

if "--emulate" in sys.argv:
    from nql.errors import ExecutionError
    def _flagging(apply):
        def wrapped(*operands):
            assert not any(rust_diff.out_of_range(o) for o in operands), operands
            result = apply(*operands)
            if rust_diff.out_of_range(result):
                rust_diff.FLAGS.add("arithmetic")
                raise ExecutionError("integer overflow")
            return result
        return wrapped
    rust_diff._flagging = _flagging

if __name__ == "__main__":
    g, n, seed, lit = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    ok = rust_diff.run(g, n, seed, lit)
    print("all explained:", ok)
