"""The 22 TPC-H business questions, written in NQL over `tpch.py`'s catalog,
plus queries over the nested `customer_orders`.

Source: the business questions of the TPC-H specification (Transaction
Processing Performance Council). The queries are written from the
questions, not translated from the specification's SQL text; constants are
adapted to the toy data. Each entry records what NQL could not express and
how the query works around it.

Translation patterns used throughout:

- A join is a correlated filter: `lineitem[l_orderkey = o_orderkey]` inside a
  projection over `orders` (nested loop; NQL has no join operator).
- `EXISTS` is `any(t.(cond))`, `NOT EXISTS` is `not any(t.(cond))`, `IN` an
  `or` chain.
- A scalar subquery that returns one row (`SELECT n_name FROM nation WHERE
  n_nationkey = s_nationkey`) has no form: `[0]` does not exist. For a number,
  `sum` over the one-element list stands in; a text value stays a list.
- `CASE WHEN c THEN x ELSE 0 END` inside an aggregate is a filter before it:
  `sum(value[c].x)`.
- A self-join needs the outer columns renamed by a projection first, because
  the inner table's input frame would shadow them.
- `ORDER BY` and `LIMIT` have no form and are dropped.
- `LIKE`, `SUBSTRING`: the data has a separate column (`p_color`,
  `c_phone_prefix`) to compare instead.
- Dates are ints `yyyymmdd`; `EXTRACT(YEAR ...)` is `/ 10000`; intervals are
  written as literal bounds.
"""

from __future__ import annotations

TPCH: list[tuple[str, str, str]] = [
    (
        "Q1 pricing summary",
        """
group(lineitem[l_shipdate <= 19980902], by: {l_returnflag, l_linestatus}).{
  l_returnflag,
  l_linestatus,
  sum_qty: sum(value.l_quantity),
  sum_base_price: sum(value.l_extendedprice),
  sum_disc_price: sum(value.(l_extendedprice * (1 - l_discount))),
  sum_charge: sum(value.(l_extendedprice * (1 - l_discount) * (1 + l_tax))),
  avg_qty: avg(value.l_quantity),
  avg_price: avg(value.l_extendedprice),
  avg_disc: avg(value.l_discount),
  count_order: count(value)
}""",
        "ORDER BY dropped.",
    ),
    (
        "Q2 minimum cost supplier",
        """
part[p_size > 10 and p_type = "STANDARD BRASS"].{
  p_partkey,
  p_brand,
  offers: partsupp[ps_partkey = p_partkey and any(supplier.(
    s_suppkey = ps_suppkey and any(nation.(
      n_nationkey = s_nationkey and any(region.(r_regionkey = n_regionkey and r_name = "EUROPE"))
    ))
  ))]
}[count(offers) > 0].{
  p_partkey,
  p_brand,
  offers,
  best: min(offers.ps_supplycost)
}.{
  p_partkey,
  p_brand,
  winners: offers[ps_supplycost = best].{
    ps_suppkey,
    ps_supplycost,
    s_name: supplier[s_suppkey = ps_suppkey].s_name,
    s_acctbal: sum(supplier[s_suppkey = ps_suppkey].s_acctbal)
  }
}""",
        "LIKE '%BRASS' is an equality on p_type; the supplier's name stays a list "
        "(no single-row slice); ORDER BY / LIMIT 100 dropped.",
    ),
    (
        "Q3 shipping priority",
        """
orders[o_orderdate < 19950315 and any(customer.(c_custkey = o_custkey and c_mktsegment = "BUILDING"))].{
  o_orderkey,
  o_orderdate,
  o_shippriority,
  revenue: sum(lineitem[l_orderkey = o_orderkey and l_shipdate > 19950315].(l_extendedprice * (1 - l_discount)))
}[revenue > 0.0]""",
        "ORDER BY revenue DESC LIMIT 10 dropped.",
    ),
    (
        "Q4 order priority checking",
        """
group(orders[
  o_orderdate >= 19930701 and o_orderdate < 19940701
  and any(lineitem.(l_orderkey = o_orderkey and l_commitdate < l_receiptdate))
], by: {o_orderpriority}).{o_orderpriority, order_count: count(value)}""",
        "Window widened to a year for the toy data; ORDER BY dropped.",
    ),
    (
        "Q5 local supplier volume",
        """
nation[any(region.(r_regionkey = n_regionkey and r_name = "ASIA"))].{
  n_name,
  revenue: sum(lineitem[
    any(supplier.(s_suppkey = l_suppkey and s_nationkey = n_nationkey))
    and any(orders.(
      o_orderkey = l_orderkey and o_orderdate >= 19940101 and o_orderdate < 19960101
      and any(customer.(c_custkey = o_custkey and c_nationkey = n_nationkey))
    ))
  ].(l_extendedprice * (1 - l_discount)))
}[revenue > 0.0]""",
        "Six-way join as nested correlated filters from nation outwards; the "
        "inner join drops nations without revenue, hence the final filter.",
    ),
    (
        "Q6 forecasting revenue change",
        """
sum(lineitem[
  l_shipdate >= 19940101 and l_shipdate < 19950101
  and l_discount >= 0.05 and l_discount <= 0.07 and l_quantity < 24
].(l_extendedprice * l_discount))""",
        "",
    ),
    (
        "Q7 volume shipping",
        """
{
  window: lineitem[l_shipdate >= 19950101 and l_shipdate <= 19961231],
  france_to_germany: group(window[
    any(supplier.(s_suppkey = l_suppkey and any(nation.(n_nationkey = s_nationkey and n_name = "FRANCE"))))
    and any(orders.(o_orderkey = l_orderkey and any(customer.(
      c_custkey = o_custkey and any(nation.(n_nationkey = c_nationkey and n_name = "GERMANY"))
    ))))
  ].{l_year: l_shipdate / 10000, volume: l_extendedprice * (1 - l_discount)}, by: {l_year}).{l_year, revenue: sum(value.volume)},
  germany_to_france: group(window[
    any(supplier.(s_suppkey = l_suppkey and any(nation.(n_nationkey = s_nationkey and n_name = "GERMANY"))))
    and any(orders.(o_orderkey = l_orderkey and any(customer.(
      c_custkey = o_custkey and any(nation.(n_nationkey = c_nationkey and n_name = "FRANCE"))
    ))))
  ].{l_year: l_shipdate / 10000, volume: l_extendedprice * (1 - l_discount)}, by: {l_year}).{l_year, revenue: sum(value.volume)}
}""",
        "The supplier's and customer's nation names cannot be fetched per row (no "
        "single-row slice). Grouping by the nation keys fetched with sum (as Q9 "
        "does) would also work; this version writes the two directions as two "
        "groups instead.",
    ),
    (
        "Q8 national market share",
        """
group(lineitem[
  any(part.(p_partkey = l_partkey and p_type = "ECONOMY ANODIZED STEEL"))
  and any(orders.(
    o_orderkey = l_orderkey and o_orderdate >= 19950101 and o_orderdate <= 19961231
    and any(customer.(c_custkey = o_custkey and any(nation.(
      n_nationkey = c_nationkey and any(region.(r_regionkey = n_regionkey and r_name = "AMERICA"))
    ))))
  ))
].{
  o_year: sum(orders[o_orderkey = l_orderkey].o_orderdate) / 10000,
  volume: l_extendedprice * (1 - l_discount),
  brazil: any(supplier.(s_suppkey = l_suppkey and any(nation.(n_nationkey = s_nationkey and n_name = "BRAZIL"))))
}, by: {o_year}).{
  o_year,
  mkt_share: sum(value[brazil].volume) / sum(value.volume)
}""",
        "CASE WHEN nation = 'BRAZIL' becomes a filter inside the aggregate; the "
        "order date is a scalar subquery written as sum over one element.",
    ),
    (
        "Q9 product type profit",
        """
group(lineitem[any(part.(p_partkey = l_partkey and p_color = "green"))].{
  s_nation: sum(supplier[s_suppkey = l_suppkey].s_nationkey),
  o_year: sum(orders[o_orderkey = l_orderkey].o_orderdate) / 10000,
  amount: l_extendedprice * (1 - l_discount)
    - sum(partsupp[ps_partkey = l_partkey and ps_suppkey = l_suppkey].ps_supplycost) * l_quantity
}, by: {s_nation, o_year}).{
  nation: nation[n_nationkey = s_nation].n_name,
  o_year,
  sum_profit: sum(value.amount)
}""",
        "Groups by the nation key (an int, fetchable with sum) and fetches the "
        "name afterwards as a list; LIKE '%green%' is p_color.",
    ),
    (
        "Q10 returned item reporting",
        """
customer.{
  c_custkey,
  c_name,
  c_acctbal,
  c_phone_prefix,
  nation: nation[n_nationkey = c_nationkey].n_name,
  revenue: sum(lineitem[
    l_returnflag = "R"
    and any(orders.(o_orderkey = l_orderkey and o_custkey = c_custkey
      and o_orderdate >= 19931001 and o_orderdate < 19950101))
  ].(l_extendedprice * (1 - l_discount)))
}[revenue > 0.0]""",
        "ORDER BY / LIMIT 20 dropped.",
    ),
    (
        "Q11 important stock identification",
        """
{
  german: partsupp[any(supplier.(
    s_suppkey = ps_suppkey and any(nation.(n_nationkey = s_nationkey and n_name = "GERMANY"))
  ))],
  total: sum(german.(ps_supplycost * ps_availqty)),
  important: group(german.{ps_partkey, v: ps_supplycost * ps_availqty}, by: {ps_partkey}).{
    ps_partkey,
    stock: sum(value.v)
  }[stock > total * 0.05]
}""",
        "The HAVING subquery is a sibling (`total`), read inside the filter.",
    ),
    (
        "Q12 shipping modes and order priority",
        """
group(lineitem[
  (l_shipmode = "MAIL" or l_shipmode = "SHIP")
  and l_commitdate < l_receiptdate and l_shipdate < l_commitdate
  and l_receiptdate >= 19940101 and l_receiptdate < 19960101
].{
  l_shipmode,
  urgent: any(orders.(o_orderkey = l_orderkey and (o_orderpriority = "1-URGENT" or o_orderpriority = "2-HIGH")))
}, by: {l_shipmode}).{
  l_shipmode,
  high_line_count: count(value[urgent]),
  low_line_count: count(value[not urgent])
}""",
        "CASE inside SUM becomes count of a filter.",
    ),
    (
        "Q13 customer distribution",
        """
group(customer.{
  c_custkey,
  c_count: count(orders[o_custkey = c_custkey and o_special != "special requests"])
}, by: {c_count}).{c_count, custdist: count(value)}""",
        "The LEFT OUTER JOIN is natural: every customer gets its (possibly empty) "
        "list of orders. NOT LIKE is an inequality on o_special.",
    ),
    (
        "Q14 promotion effect",
        """
{
  window: lineitem[l_shipdate >= 19950101 and l_shipdate < 19960101],
  promo: sum(window[any(part.(p_partkey = l_partkey and (p_type = "PROMO BRUSHED COPPER" or p_type = "PROMO PLATED TIN")))].(l_extendedprice * (1 - l_discount))),
  total: sum(window.(l_extendedprice * (1 - l_discount)))
}.{promo_revenue: 100.0 * promo / total}""",
        "LIKE 'PROMO%' is an or-chain over the PROMO types.",
    ),
    (
        "Q15 top supplier",
        """
{
  revenue: supplier.{
    s_suppkey,
    s_name,
    total: sum(lineitem[l_suppkey = s_suppkey and l_shipdate >= 19960101 and l_shipdate < 19970101].(l_extendedprice * (1 - l_discount)))
  },
  top: revenue[total = max(revenue.total)]
}""",
        "The view is a sibling; max over it is read inside the filter.",
    ),
    (
        "Q16 parts/supplier relationship",
        """
group(part[p_brand != "Brand#45" and p_size >= 5].{
  p_brand,
  p_type,
  p_size,
  p_partkey
}, by: {p_brand, p_type, p_size}).{
  p_brand,
  p_type,
  p_size,
  supplier_cnt: count(group(partsupp[
    any(value.(p_partkey = ps_partkey)) and not any(supplier.(s_suppkey = ps_suppkey and s_acctbal < 0.0))
  ], by: {ps_suppkey}))
}""",
        "COUNT(DISTINCT ps_suppkey) is the count of a group by ps_suppkey over the "
        "group's partsupp rows; the complaints LIKE is s_acctbal < 0, the type "
        "predicate (NOT LIKE) is dropped.",
    ),
    (
        "Q17 small-quantity-order revenue",
        """
sum(lineitem.{pk: l_partkey, q: l_quantity, price: l_extendedprice}[
  any(part.(p_partkey = pk and p_brand = "Brand#23"))
  and q < 0.6 * avg(lineitem[l_partkey = pk].l_quantity)
].price) / 7.0""",
        "Self-join: the outer columns are renamed by a projection so that the inner "
        "lineitem's frame does not shadow them.",
    ),
    (
        "Q18 large volume customer",
        """
orders.{
  o_orderkey,
  o_custkey,
  o_orderdate,
  o_totalprice,
  qty: sum(lineitem[l_orderkey = o_orderkey].l_quantity)
}[qty > 100].{
  c_name: customer[c_custkey = o_custkey].c_name,
  o_orderkey,
  o_orderdate,
  o_totalprice,
  qty
}""",
        "IN (subquery with HAVING) becomes a computed column and a filter on it.",
    ),
    (
        "Q19 discounted revenue",
        """
sum(lineitem[
  (l_shipmode = "AIR" or l_shipmode = "REG AIR") and l_shipinstruct = "DELIVER IN PERSON"
  and any(part.(p_partkey = l_partkey and (
    (p_brand = "Brand#12" and (p_container = "SM CASE" or p_container = "SM BOX") and l_quantity >= 1 and l_quantity <= 21 and p_size <= 25)
    or (p_brand = "Brand#23" and (p_container = "MED BAG" or p_container = "MED BOX") and l_quantity >= 10 and l_quantity <= 30 and p_size <= 35)
    or (p_brand = "Brand#34" and (p_container = "LG CASE" or p_container = "LG BOX") and l_quantity >= 20 and l_quantity <= 40 and p_size <= 45)
  )))
].(l_extendedprice * (1 - l_discount)))""",
        "",
    ),
    (
        "Q20 potential part promotion",
        """
supplier[
  any(nation.(n_nationkey = s_nationkey and n_name = "CANADA"))
  and count(partsupp.{pk: ps_partkey, sk: ps_suppkey, avail: ps_availqty}[
    sk = s_suppkey
    and any(part.(p_partkey = pk and p_color = "forest"))
    and count(lineitem[l_partkey = pk and l_suppkey = sk and l_shipdate >= 19940101 and l_shipdate < 19960101]) > 0
    and avail > 0.5 * sum(lineitem[l_partkey = pk and l_suppkey = sk and l_shipdate >= 19940101 and l_shipdate < 19960101].l_quantity)
  ]) > 0
].{s_name}""",
        "Nested IN subqueries become a count of a correlated filter. SQL's "
        "comparison with the SUM of no rows is NULL, which excludes the part; in "
        "NQL the sum is 0, so the query requires a shipment explicitly.",
    ),
    (
        "Q21 suppliers who kept orders waiting",
        """
supplier[any(nation.(n_nationkey = s_nationkey and n_name = "SAUDI ARABIA"))].{
  s_name,
  numwait: count(lineitem.{ok: l_orderkey, sk: l_suppkey, late: l_receiptdate > l_commitdate}[
    sk = s_suppkey and late
    and any(orders.(o_orderkey = ok and o_orderstatus = "F"))
    and any(lineitem.(l_orderkey = ok and l_suppkey != sk))
    and not any(lineitem.(l_orderkey = ok and l_suppkey != sk and l_receiptdate > l_commitdate))
  ])
}[numwait > 0]""",
        "EXISTS / NOT EXISTS over a self-join of lineitem; the outer columns are renamed first.",
    ),
    (
        "Q22 global sales opportunity",
        """
{
  avg_bal: avg(customer[c_acctbal > 0.0 and c_phone_prefix < 30].c_acctbal),
  result: group(customer[
    c_phone_prefix < 30 and c_acctbal > avg_bal and not any(orders.(o_custkey = c_custkey))
  ].{cntrycode: c_phone_prefix, c_acctbal}, by: {cntrycode}).{
    cntrycode,
    numcust: count(value),
    totacctbal: sum(value.c_acctbal)
  }
}""",
        "SUBSTRING(c_phone, 1, 2) IN (...) is a separate prefix column.",
    ),
]

# Queries over the nested customer -> orders -> lineitems catalog entry: what
# SQL needs joins and GROUP BY for is a path here.
NESTED: list[tuple[str, str, str]] = [
    (
        "N1 revenue per customer and order",
        """
customer_orders.{
  c_name,
  order_stats: orders.{
    o_orderkey,
    revenue: sum(lineitems.(l_extendedprice * (1 - l_discount))),
    late: count(lineitems[l_receiptdate > l_commitdate])
  }[revenue > 0.0],
  total: sum(orders.lineitems.(l_extendedprice * (1 - l_discount)))
}""",
        "A sibling named like a field shadows it for later siblings: `orders: "
        "orders.{...}` would hide the field `orders` from `total`.",
    ),
    (
        "N2 customers whose every order shipped on time",
        """
customer_orders[count(orders) > 0 and all(orders.(all(lineitems.(l_receiptdate <= l_commitdate + 100))))].{
  c_name,
  c_mktsegment,
  n_orders: count(orders)
}""",
        "",
    ),
    (
        "N3 ship modes per customer segment",
        """
group(customer_orders, by: {c_mktsegment}).{
  c_mktsegment,
  customers: count(value),
  modes: group(value.orders.lineitems, by: {l_shipmode}).{l_shipmode, n: count(value)},
  big_orders: count(value.orders[o_totalprice > 50000.0])
}""",
        "Without flatten, `modes` groups the line items of each order separately "
        "(one list per customer, per order), not the segment's line items as one "
        "list; `big_orders` counts over every customer's orders, as intended.",
    ),
    (
        "N4 per-order line statistics against the customer's average",
        """
customer_orders[count(orders) > 0].{
  c_name,
  avg_total: avg(orders.o_totalprice),
  above: orders[o_totalprice > avg_total].{
    o_orderkey,
    lines: count(lineitems),
    max_qty: max(lineitems.l_quantity) * count(lineitems[l_quantity > 0]) / count(lineitems),
    share: o_totalprice / avg_total
  }
}""",
        "max of an order's line items: every order has at least one.",
    ),
]
