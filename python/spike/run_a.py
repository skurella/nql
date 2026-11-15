import sys
from nql.optimizer import rules_py as R
from nql.optimizer.passes import optimize_passes, optimize_normalizing, optimize_worklist
from spike.harness import corpus_queries, run, summarize, failures

sets = {"corpus": corpus_queries(), "generated": open("spike/generated.txt").read().splitlines()}
configs = {
    "A1 passes": lambda r: optimize_passes(r),
    "A1 no-restrict": lambda r: optimize_passes(r, passes=[R.SHORTCUT + R.FOLD + R.LIFT]),
    "A2 normalizing": lambda r: optimize_normalizing(r),
    "A3 worklist": lambda r: optimize_worklist(r),
}
for set_name, qs in sets.items():
    for name, opt in configs.items():
        rs = run(opt, qs)
        print(summarize(f"{set_name}: {name}", rs))
        f = failures(rs, 4)
        if f:
            print(f)
