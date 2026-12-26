# A view in two processes

```
here:   Postgres (customers, orders) + Kafka (clicks)  ->  a nested view  ->  topic of changes
there:  the topic of changes  ->  the same value  ->  SQLite table, alerts, a file of it all
```

`./run.sh` starts the servers, runs both with `nq run`, and for 24 seconds
places, updates, moves and deletes orders, renames customers and sends clicks,
some late and some twice, while it kills either process with SIGKILL. At the
end `there` holds what one run of the query over the final data gives, the
topic is numbered without gaps, and `nq status` shows where each is. It prints
the latency from the commit in Postgres to the row in the other process.

It is the test `crates/nq/tests/live`.

- `here/nq.yaml`, `there/nq.yaml` are the two processes; each keeps its state
  in `.nq/state` and goes on from it after a restart.
- The topic of changes is one partition that keeps everything: a reader that
  starts reads it from the start.
- The alerts are a view like the others, so the file holds those who are over
  the limit now, each once.
- "Clicks today" is left out: a view does not change by time passing alone.
