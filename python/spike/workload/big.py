"""Production-scale NQL queries over the TPC-H catalog, generated.

Long production SQL is mostly a chain of CTEs: views defined from tables and
earlier views, joined and aggregated, then a final SELECT over a few of them.
The NQL form is a struct literal whose items are the views (an item reads
earlier items by name, as a CTE does), followed by a projection selecting
some of them:

    {
      v1: lineitem[l_shipdate >= 19940101],
      v2: v1.{l_orderkey, rev: l_extendedprice * (1 - l_discount),
              n_orders: count(orders[o_orderkey = l_orderkey])},
      s3: sum(v2.rev),
      v4: group(v2, by: {l_orderkey}).{l_orderkey, total: sum(value.rev)}[total > s3 * 0.01],
      ...
    }.{r1: v4, r2: s3}

Definitions are filters, projections with computed and correlated columns,
groups, semi-joins (`any`) and scalar aggregates. Unselected views are dead,
as unused CTEs are in real workloads. Deterministic for a seed.
"""

from __future__ import annotations

import random
from dataclasses import dataclass

from spike.workload.tpch import COLUMNS
from nql.types import FloatType, IntType, TextType

KIND = {IntType: "int", FloatType: "float", TextType: "text"}
BASE: dict[str, dict[str, str]] = {
    table: {name: KIND[type(t)] for name, t in cols} for table, cols in COLUMNS.items()
}
# Join keys: (table, column) pairs that refer to each other.
KEYS = {
    "orderkey": [("orders", "o_orderkey"), ("lineitem", "l_orderkey")],
    "custkey": [("customer", "c_custkey"), ("orders", "o_custkey")],
    "partkey": [("part", "p_partkey"), ("partsupp", "ps_partkey"), ("lineitem", "l_partkey")],
    "suppkey": [("supplier", "s_suppkey"), ("partsupp", "ps_suppkey"), ("lineitem", "l_suppkey")],
    "nationkey": [
        ("nation", "n_nationkey"),
        ("customer", "c_nationkey"),
        ("supplier", "s_nationkey"),
    ],
    "regionkey": [("region", "r_regionkey"), ("nation", "n_regionkey")],
}
LITERALS = {
    "int": ["0", "1", "5", "10", "24", "19940101", "19950101", "19960101"],
    "float": ["0.0", "0.05", "100.0", "1000.0", "50000.0"],
    "text": ['"R"', '"F"', '"AIR"', '"BUILDING"', '"1-URGENT"', '"Brand#23"', '"GERMANY"'],
}


@dataclass
class View:
    name: str
    fields: dict[str, str]
    origin: str  # the base table its rows come from (for shadowing)
    is_table: bool = True


class BigGen:
    def __init__(self, seed: int) -> None:
        self.r = random.Random(seed)
        self.n = 0
        self.views: list[View] = []
        self.scalars: list[str] = []

    def fresh(self, prefix: str) -> str:
        self.n += 1
        return f"{prefix}{self.n}"

    def source(self) -> View:
        tables = [v for v in self.views if v.is_table]
        if tables and self.r.random() < 0.7:
            # Prefer recent views: chains are what make CTE queries deep.
            return self.r.choice(tables[-6:]) if self.r.random() < 0.7 else self.r.choice(tables)
        table = self.r.choice(["lineitem", "orders", "customer", "part", "partsupp", "supplier"])
        return View(table, BASE[table], table)

    def numeric(self, v: View) -> list[str]:
        return [f for f, k in v.fields.items() if k in ("int", "float")]

    def comparison(self, v: View, inner: bool = False) -> str:
        field = self.r.choice(list(v.fields))
        kind = v.fields[field]
        if kind == "text":
            return f"{field} {self.r.choice(['=', '!='])} {self.r.choice(LITERALS['text'])}"
        op = self.r.choice(["<", "<=", ">", ">=", "!="])
        if self.scalars and not inner and self.r.random() < 0.3:
            other = f"{self.r.choice(self.scalars)} * 0.01"
        else:
            other = self.r.choice(LITERALS[kind])
        return f"{field} {op} {other}"

    def predicate(self, v: View, inner: bool = False) -> str:
        parts = [self.comparison(v, inner) for _ in range(self.r.randint(1, 3))]
        return f" {self.r.choice(['and', 'or'])} ".join(parts)

    def correlated(self, v: View) -> str | None:
        """An aggregate over another table, joined on a key column of v's
        rows: `count(orders[o_custkey = c_custkey])`."""
        options = []
        for pairs in KEYS.values():
            mine = [col for _, col in pairs if col in v.fields]
            for table, col in pairs:
                if table != v.origin and mine and not any(c in BASE[table] for c in v.fields):
                    options.append((table, col, mine[0]))
        if not options:
            return None
        table, col, mine = self.r.choice(options)
        target = View(table, BASE[table], table)
        cond = f"{col} = {mine}"
        if self.r.random() < 0.5:
            cond += f" and {self.predicate(target, inner=True)}"
        nums = [f for f in self.numeric(target) if not f.endswith("key")]
        agg = self.r.choice(["count", "sum", "any"]) if nums else "count"
        if agg == "count":
            return f"count({table}[{cond}])"
        if agg == "any":
            return f"any({table}.({cond}))"
        return f"sum({table}[{cond}].{self.r.choice(nums)})"

    def definition(self) -> str:
        v = self.source()
        name = self.fresh("v")
        r = self.r.random()
        if r < 0.22:
            self.views.append(View(name, v.fields, v.origin))
            return f"{name}: {v.name}[{self.predicate(v)}]"
        if r < 0.5:
            keep = self.r.sample(list(v.fields), min(len(v.fields), self.r.randint(1, 4)))
            fields = {f: v.fields[f] for f in keep}
            items = list(keep)
            nums = self.numeric(v)
            for _ in range(self.r.randint(1, 3)):
                col = self.fresh("c")
                corr = self.correlated(v) if self.r.random() < 0.5 else None
                if corr is not None:
                    items.append(f"{col}: {corr}")
                    fields[col] = (
                        "bool"
                        if corr.startswith("any")
                        else ("int" if corr.startswith("count") else "float")
                    )
                elif nums:
                    a, b = self.r.choice(nums), self.r.choice(nums)
                    items.append(f"{col}: {a} * {self.r.choice(['1', '2', '0.5'])} + {b}")
                    fields[col] = "float"
            fields = {f: k for f, k in fields.items() if k != "bool"} | {
                f: k for f, k in fields.items() if k == "bool"
            }
            self.views.append(
                View(name, {f: k for f, k in fields.items() if k != "bool"}, v.origin)
            )
            body = ",\n    ".join(items)
            return f"{name}: {v.name}.{{\n    {body}\n  }}"
        if r < 0.7:
            keys = [f for f, k in v.fields.items() if k in ("text", "int")]
            nums = [f for f in self.numeric(v) if not f.endswith("key")] or self.numeric(v)
            if not keys or not nums:
                return self.scalar(v, name)
            key = self.r.choice(keys)
            # `value` rows drop the key field, so aggregate another one.
            nums = [f for f in nums if f != key]
            if not nums:
                return self.scalar(v, name)
            num = self.r.choice(nums)
            n, total = self.fresh("n"), self.fresh("t")
            fields = {
                key: v.fields[key],
                n: "int",
                total: "float" if v.fields[num] == "float" else "int",
            }
            self.views.append(View(name, fields, name))
            having = f"[{n} > {self.r.choice(['0', '1'])}]" if self.r.random() < 0.4 else ""
            return (
                f"{name}: group({v.name}, by: {{{key}}}).{{\n"
                f"    {key},\n    {n}: count(value),\n    {total}: sum(value.{num})\n  }}{having}"
            )
        if r < 0.85:
            corr = self.correlated(v)
            if corr is None or not corr.startswith(("any", "count")):
                return self.scalar(v, name)
            cond = corr if corr.startswith("any") else f"{corr} > 0"
            self.views.append(View(name, v.fields, v.origin))
            return f"{name}: {v.name}[{cond}]"
        return self.scalar(v, name)

    def scalar(self, v: View, name: str) -> str:
        nums = self.numeric(v)
        if nums and self.r.random() < 0.7:
            expr = f"sum({v.name}.{self.r.choice(nums)})"
        else:
            expr = f"count({v.name})"
        self.scalars.append(name)
        return f"{name}: {expr}"

    def query(self, n_defs: int, n_selected: int = 5) -> str:
        defs = [self.definition() for _ in range(n_defs)]
        names = [d.split(":", 1)[0] for d in defs]
        picked = self.r.sample(names, min(n_selected, len(names)))
        selection = ", ".join(f"r{i}: {p}" for i, p in enumerate(picked))
        return "{\n  " + ",\n  ".join(defs) + "\n}.{" + selection + "}"


def big_query(n_defs: int, seed: int = 0) -> str:
    return BigGen(seed).query(n_defs)


def dashboard() -> str:
    """Every TPC-H and nested query as one report: a struct literal with one
    field per query. Shares subexpressions across queries, as a dashboard's
    queries do."""
    from spike.workload.tpch_queries import NESTED, TPCH

    items = [f"q{i}: {q.strip()}" for i, (_, q, _) in enumerate(TPCH + NESTED)]
    return "{\n" + ",\n".join(items) + "\n}"
