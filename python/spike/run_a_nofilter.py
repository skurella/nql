from nql.optimizer import rules_py as R
from nql.optimizer.passes import optimize_passes, optimize_worklist
from spike.harness import run, summarize

qs = open("spike/generated.txt").read().splitlines()
rules = [r for r in R.ALL_RULES if r is not R.filter_true]
print(summarize("A1 without filter_true", run(lambda r: optimize_passes(r, passes=[rules]), qs)))
print(summarize("A3 without filter_true", run(lambda r: optimize_worklist(r, rules), qs)))
