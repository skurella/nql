"""The same queries in duckdb alone: `python duckdb_alone.py events.parquet`."""

import statistics
import sys
import time

import duckdb

QUERIES = {
    "sum": "select sum(amount) from t",
    "count, filtered": "select count(*) from t where amount > 500",
    "filtered projection": "select id, name from t where amount > 990",
    "top 10": "select id, score from t order by score desc limit 10",
    "group": "select region, count(*), sum(amount) from t group by region",
}

connection = duckdb.connect()
connection.execute("create view t as select * from read_parquet('%s')" % sys.argv[1].replace("'", "''"))
for name, sql in QUERIES.items():
    times = []
    for _ in range(6):
        start = time.perf_counter()
        rows = connection.execute(sql).to_arrow_table().num_rows
        times.append(time.perf_counter() - start)
    print(f"{name:20} {statistics.median(times[1:]) * 1000:7.1f} ms  {rows} rows")
