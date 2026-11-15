"""What the generated set exercises."""

from nql.optimizer.core import walk, children
from nql.planner import lqp
from spike.harness import plan, execute

qs = open("spike/generated.txt").read().splitlines()
filters = data_filters = zipped = errors = empty = 0


def reads_data(n, seen=None):
    """Reaches a scan through value edges (not a lift's donor)."""
    seen = set() if seen is None else seen
    if id(n) in seen:
        return False
    seen.add(id(n))
    if isinstance(n, lqp.ScanNode):
        return True
    kids = [n.producer] if isinstance(n, lqp.LiftNode) else children(n)
    return any(reads_data(k, seen) for k in kids)


for q in qs:
    root = plan(q)
    nodes = list(walk(root))
    for n in nodes:
        if isinstance(n, lqp.FilterNode):
            filters += 1
            data_filters += reads_data(n.predicate)
    zipped += any(isinstance(n, lqp.LiftNode) and n.zip_depth > 0 for n in nodes)
    out = execute(root)
    errors += out[0] == "error"
    empty += out[0] == "ok" and out[1] == []
print(
    f"filters {filters}, predicate reads data {data_filters} ({100 * data_filters / filters:.0f}%); queries with zip_depth>0 lift {zipped}; failing {errors}; returning [] {empty}"
)
