"""stack.py PROFILE MODE: least stack (KB) each nested construct needs, by bisection on a subprocess."""
import subprocess, sys
profile, mode = sys.argv[1], sys.argv[2]
BIN = f'/tmp/claude-0/s/013218108222/scratchpad/r4review/tool/target/{profile}/stack'
C = [("{a: ", "1", "}"), ("[", "1", "]"), ("", "1", " + 1"), ("- ", "1", ""), ("", "1", " | it"), ("", "mark", " ?? mark"), ("", "mark", "!"),
     ("", "xs", ".(it)"), ("", "rows", ".{f}"), ("", "xs", "[true]"), ("", "customer", ".address"), ("xs.(", "1", ")"), ("flatten(", "xs", ")"), ("count(", "xs", ")"),
     ("group(", "xs", ")"), ("group(opt_rows, by: {a: ", "1", "})"), ("group(opt_rows, into: {v: ", "1", "})"),
     # mixtures the unit test does not have
     ("group(opt_rows, by: {a: [", "1", "]})"), ("group(opt_rows, into: {v: 1 + ", "1", "})"), ("group(opt_rows, into: {v: count(", "xs", ")})"),
     ("xs.(x => ", "1", ")"), ("xs.{a: ", "1", "}"), ("xs[", "true", "]"), ("xs[x => ", "true", "]"), ("1 + ", "1", ""), ("mark ?? ", "1", ""), ("1 | ", "1", ""), ("xs | x => ", "1", ""),
     ("has_value(", "mark", ")"), ("list(", "int", ")"), ("", "int", "?"), ("single(", "deep", ")"), ("-", "1", "!"), ("[{a: count(xs.(group(opt_rows, into: {v: ", "1", "})))}]"),
     ("{a: 1 + ", "1", "}"), ("count(xs.(", "1", "))"), ("count([", "1", "])"), ("(", "1", ")")]
if len(sys.argv) > 3: C = C[int(sys.argv[3]):int(sys.argv[4])]
def ok(kb, c):
    r = subprocess.run([BIN, mode, str(kb * 1024), *c], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else None
for c in C:
    lo, hi = 8, 65536
    info = ok(hi, c)
    while hi - lo > max(4, hi // 100):
        mid = (lo + hi) // 2
        if ok(mid, c): hi = mid
        else: lo = mid
    n, depth, built = info.split()
    print(f'{hi:6d} KB  n={n:>3} depth={depth:>3} built={built:5} {hi * 1024 // int(depth):6d} B/depth  {c[0]}…{c[1]}…{c[2]}', flush=True)
