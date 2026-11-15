"""A TPC-H-shaped catalog at toy scale, with deterministic data.

The schema follows the TPC-H tables (region, nation, supplier, customer,
part, partsupp, orders, lineitem) with their usual column names. Dates are
ints `yyyymmdd`, money is float. Plus `customer_orders`, the same customers
with their orders nested, each order with its line items nested: the shape
NQL can express directly and SQL cannot.

Data is generated, not taken from TPC's dbgen: a few rows per table, enough
that joins (written as correlated filters) and groups are non-trivial.
"""

from __future__ import annotations

import random

from nql.catalog import SchemaCatalog
from nql.types import Alignment, FieldDef, FloatType, IntType, NqlType, StructType, TextType

I, F, T = IntType(), FloatType(), TextType()

COLUMNS: dict[str, list[tuple[str, object]]] = {
    "region": [("r_regionkey", I), ("r_name", T)],
    "nation": [("n_nationkey", I), ("n_name", T), ("n_regionkey", I)],
    "supplier": [("s_suppkey", I), ("s_name", T), ("s_nationkey", I), ("s_acctbal", F)],
    "customer": [
        ("c_custkey", I),
        ("c_name", T),
        ("c_nationkey", I),
        ("c_acctbal", F),
        ("c_mktsegment", T),
        ("c_phone_prefix", I),
    ],
    "part": [
        ("p_partkey", I),
        ("p_name", T),
        ("p_brand", T),
        ("p_type", T),
        ("p_size", I),
        ("p_container", T),
        ("p_retailprice", F),
        ("p_color", T),
    ],
    "partsupp": [("ps_partkey", I), ("ps_suppkey", I), ("ps_availqty", I), ("ps_supplycost", F)],
    "orders": [
        ("o_orderkey", I),
        ("o_custkey", I),
        ("o_orderstatus", T),
        ("o_totalprice", F),
        ("o_orderdate", I),
        ("o_orderpriority", T),
        ("o_shippriority", I),
        ("o_special", T),
    ],
    "lineitem": [
        ("l_orderkey", I),
        ("l_partkey", I),
        ("l_suppkey", I),
        ("l_linenumber", I),
        ("l_quantity", I),
        ("l_extendedprice", F),
        ("l_discount", F),
        ("l_tax", F),
        ("l_returnflag", T),
        ("l_linestatus", T),
        ("l_shipdate", I),
        ("l_commitdate", I),
        ("l_receiptdate", I),
        ("l_shipmode", T),
        ("l_shipinstruct", T),
    ],
}

REGIONS = ["AFRICA", "AMERICA", "ASIA", "EUROPE", "MIDDLE EAST"]
NATIONS = [
    ("ALGERIA", 0),
    ("ARGENTINA", 1),
    ("BRAZIL", 1),
    ("CANADA", 1),
    ("EGYPT", 4),
    ("FRANCE", 3),
    ("GERMANY", 3),
    ("INDIA", 2),
    ("JAPAN", 2),
    ("SAUDI ARABIA", 4),
]
SEGMENTS = ["AUTOMOBILE", "BUILDING", "FURNITURE", "MACHINERY", "HOUSEHOLD"]
PRIORITIES = ["1-URGENT", "2-HIGH", "3-MEDIUM", "4-NOT SPECIFIED", "5-LOW"]
SHIPMODES = ["AIR", "MAIL", "SHIP", "TRUCK", "RAIL", "FOB", "REG AIR"]
INSTRUCT = ["DELIVER IN PERSON", "COLLECT COD", "NONE", "TAKE BACK RETURN"]
CONTAINERS = ["SM CASE", "SM BOX", "MED BAG", "MED BOX", "LG CASE", "LG BOX", "JUMBO PKG"]
TYPES = ["STANDARD BRASS", "PROMO BRUSHED COPPER", "ECONOMY ANODIZED STEEL", "PROMO PLATED TIN"]
COLORS = ["forest", "green", "blue", "red", "khaki"]
BRANDS = ["Brand#12", "Brand#23", "Brand#34", "Brand#45"]


def _date(r: random.Random, lo: int = 1992, hi: int = 1998) -> int:
    return r.randint(lo, hi) * 10000 + r.randint(1, 12) * 100 + r.randint(1, 28)


def _add_days(d: int, n: int) -> int:
    # Coarse: months of 28 days, enough for comparisons.
    y, m, day = d // 10000, d // 100 % 100, d % 100
    day += n
    while day > 28:
        day -= 28
        m += 1
        if m > 12:
            m, y = 1, y + 1
    return y * 10000 + m * 100 + day


def generate(seed: int = 0, scale: int = 1) -> dict[str, list[dict[str, object]]]:
    r = random.Random(seed)
    data: dict[str, list[dict[str, object]]] = {}
    data["region"] = [{"r_regionkey": i, "r_name": n} for i, n in enumerate(REGIONS)]
    data["nation"] = [
        {"n_nationkey": i, "n_name": n, "n_regionkey": rk} for i, (n, rk) in enumerate(NATIONS)
    ]
    n_supp, n_cust, n_part, n_ord = 8 * scale, 12 * scale, 10 * scale, 30 * scale
    data["supplier"] = [
        {
            "s_suppkey": i,
            "s_name": f"Supplier#{i:03d}",
            "s_nationkey": r.randrange(10),
            "s_acctbal": round(r.uniform(-500, 5000), 2),
        }
        for i in range(n_supp)
    ]
    data["customer"] = [
        {
            "c_custkey": i,
            "c_name": f"Customer#{i:03d}",
            "c_nationkey": r.randrange(10),
            "c_acctbal": round(r.uniform(-500, 5000), 2),
            "c_mktsegment": r.choice(SEGMENTS),
            "c_phone_prefix": 10 + r.randrange(25),
        }
        for i in range(n_cust)
    ]
    data["part"] = [
        {
            "p_partkey": i,
            "p_name": f"{r.choice(COLORS)} part {i}",
            "p_brand": r.choice(BRANDS),
            "p_type": r.choice(TYPES),
            "p_size": r.randint(1, 50),
            "p_container": r.choice(CONTAINERS),
            "p_retailprice": round(r.uniform(900, 2000), 2),
            "p_color": r.choice(COLORS),
        }
        for i in range(n_part)
    ]
    data["partsupp"] = [
        {
            "ps_partkey": p,
            "ps_suppkey": s,
            "ps_availqty": r.randint(1, 9999),
            "ps_supplycost": round(r.uniform(1, 1000), 2),
        }
        for p in range(n_part)
        for s in r.sample(range(n_supp), 2)
    ]
    orders, items = [], []
    for o in range(n_ord):
        date = _date(r)
        lines = []
        for ln in range(r.randint(1, 5)):
            part = r.randrange(n_part)
            ship = _add_days(date, r.randint(1, 120))
            lines.append(
                {
                    "l_orderkey": o,
                    "l_partkey": part,
                    "l_suppkey": r.choice(
                        [ps["ps_suppkey"] for ps in data["partsupp"] if ps["ps_partkey"] == part]
                    ),
                    "l_linenumber": ln + 1,
                    "l_quantity": r.randint(1, 50),
                    "l_extendedprice": round(r.uniform(900, 90000), 2),
                    "l_discount": r.choice([0.0, 0.02, 0.05, 0.06, 0.07, 0.1]),
                    "l_tax": r.choice([0.0, 0.02, 0.04, 0.08]),
                    "l_returnflag": r.choice(["R", "A", "N"]),
                    "l_linestatus": r.choice(["O", "F"]),
                    "l_shipdate": ship,
                    "l_commitdate": _add_days(date, r.randint(30, 90)),
                    "l_receiptdate": _add_days(ship, r.randint(1, 30)),
                    "l_shipmode": r.choice(SHIPMODES),
                    "l_shipinstruct": r.choice(INSTRUCT),
                }
            )
        items += lines
        orders.append(
            {
                "o_orderkey": o,
                "o_custkey": r.randrange(n_cust),
                "o_orderstatus": r.choice(["O", "F", "P"]),
                "o_totalprice": round(sum(float(x["l_extendedprice"]) for x in lines), 2),  # type: ignore[arg-type]
                "o_orderdate": date,
                "o_orderpriority": r.choice(PRIORITIES),
                "o_shippriority": 0,
                "o_special": r.choice(["none", "special requests", "pending"]),
            }
        )
    data["orders"], data["lineitem"] = orders, items
    data["customer_orders"] = [
        {
            **c,
            "orders": [
                {**o, "lineitems": [li for li in items if li["l_orderkey"] == o["o_orderkey"]]}
                for o in orders
                if o["o_custkey"] == c["c_custkey"]
            ],
        }
        for c in data["customer"]
    ]
    return data


def _row_type(table: str) -> StructType:
    return StructType(tuple(FieldDef(n, NqlType(t)) for n, t in COLUMNS[table]))  # type: ignore[arg-type]


def build_catalog(seed: int = 0, scale: int = 1) -> SchemaCatalog:
    data = generate(seed, scale)
    catalog = SchemaCatalog()
    for table in COLUMNS:
        catalog.register(table, NqlType(_row_type(table), (Alignment(),)), data[table])
    lineitems = NqlType(_row_type("lineitem"), (Alignment(),))
    orders = NqlType(
        StructType((*_row_type("orders").fields, FieldDef("lineitems", lineitems))), (Alignment(),)
    )
    nested = StructType((*_row_type("customer").fields, FieldDef("orders", orders)))
    catalog.register("customer_orders", NqlType(nested, (Alignment(),)), data["customer_orders"])
    return catalog


def build_variant(base: SchemaCatalog, seed: int) -> SchemaCatalog:
    """Same types and alignments, data from another seed and scale."""
    data = generate(seed)
    catalog = SchemaCatalog()
    for name in base.names():
        catalog.register(name, base.get_type(name), data[name])
    return catalog
