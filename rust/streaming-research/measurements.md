# Does the work per change grow with the change, or with the data?

Mostly with the change. Two kinds of query do not: those where every row of the
result changes, and those on a node with no rule of its own. The first few
changes after the first step can also be slow, which is mostly glibc's
allocator.

`cargo run --release -p nql --example maintain_growth [-- case...]` gives the
tables below.

**Machine and load.** 4 vCPU Intel Xeon at 2.30 GHz, 15 GB, no swap, shared
with other work (load average 5 to 9 during the runs). Times are the CPU time
of the one thread that works (`CLOCK_THREAD_CPUTIME_ID`), so waiting for a core
is not counted. Cache contention still is: two runs of one cell differ by up to
about 1.5x, and in one case 3x. Read differences smaller than that as noise.

**What is timed.** One `View::step` with one changed row, up to 200 times (fewer
where 2 s of CPU is spent sooner, at least 5). The same with 100 changed rows,
up to 5 times. Freeing the change the step gives back is not timed. Keyed tables
are in memory (`package::testing::Tables`) and report row changes; a log is
given to the view as a follow gives it: no rows, then appends. The rows for
`sessions` were measured later, after `sessions` got a rule of its own.

## Time of one change (µs of CPU, median / worst)

| case | 1k | 10k | 100k | 1M |
|---|---|---|---|---|
| filter, keyed: total changed | 17.7 / 113 | 19.7 / 93.5 | 18.0 / 82.6 | 26.7 / 103 |
| filter, log: appended | 10.1 / 49.2 | 10.2 / 62.8 | 15.4 / 67.5 | 15.4 / 57.6 |
| nested customers: order inserted | 67.3 / 160 | 76.9 / 175 | 95.9 / 191 | 115 / 217 |
| nested customers: order moved | 116 / 221 | 131 / 221 | 169 / 454 | 195 / 305 |
| nested customers: customer renamed | 14.5 / 100 | 15.6 / 105 | 18.1 / 502 | 19.9 / 592 |
| one big document: one order's total | 39.8 / 158 | 41.9 / 132 | 47.4 / 224 | 51.3 / 140 |
| group, 100 groups: total changed | 52.2 / 141 | 56.9 / 157 | 66.8 / 174 | 70.9 / 199 |
| group, n/10 groups: total changed | 50.1 / 155 | 44.2 / 127 | 54.2 / 135 | 76.4 / 151 |
| top 10: a top row leaves | 25.8 / 71.8 | 26.2 / 73.4 | 29.6 / 90.3 | 103 / 249 |
| max: maximum deleted | 6.3 / 51.0 | 7.1 / 116 | 8.4 / 75.6 | 8.9 / 95.9 |
| distinct: key changed | 17.9 / 93.0 | 22.7 / 102 | 30.4 / 143 | 37.8 / 126 |
| join() of a group's texts: name changed | 60.0 / 135 | 331 / 447 | 5053 / 5629 | 81316 / 101819 |
| share of total: total changed | 3769 / 4110 | 55057 / 60369 | 722469 / 751939 | 8749975 / 9093222 |
| per-minute window, log: event appended | 20.5 / 109 | 21.0 / 121 | 23.4 / 107 | 26.2 / 96.8 |
| join of two logs: payment appended | 32.5 / 113 | 42.6 / 137 | 53.9 / 168 | 70.4 / 113774 |
| join of two logs: order appended | 20.1 / 92.4 | 22.8 / 113 | 28.8 / 99.7 | 35.0 / 104 |
| join of two logs in a time, 3 keys: payment appended | 9.8 / 48.6 | 12.1 / 51.9 | 14.7 / 7340 | 16.6 / 20653 |
| join of two logs in a time, 3 keys: order appended | 90.7 / 149 | 113 / 161 | 121 / 189 | 130 / 210 |
| sessions, log: event appended | 22.4 / 108 | 26.7 / 118 | 28.1 / 86.9 | 29.0 / 135 |
| sessions per user, log: event appended | 181 / 362 | 179 / 353 | 136 / 411 | 221 / 2650 |

"Join of two logs" is `orders.{id, paid: sum(payments[order_id = id].amount)}`;
"join() of a group's texts" is
`group(orders, by: {k}).{k, names: join(value.name, ",")}`, 100 groups. In
"one big document" one customer has all the orders, so at 10k it is one
customer with 10k of them. "Sessions, log" is
`sessions(events, at: ts, gap: "30 seconds").{start, n: count(value)}`, and
"sessions per user" the same per user of 1000 under `group`, flattened.

### 100 changed rows in one step (µs)

| case | 1k | 10k | 100k | 1M |
|---|---|---|---|---|
| filter, keyed: total changed | 1078 | 1452 | 1752 | 2387 |
| filter, log: appended | 586 | 596 | 903 | 888 |
| nested customers: order inserted | 4909 | 6002 | 8949 | 11059 |
| nested customers: order moved | 5953 | 8888 | 19152 | 24910 |
| nested customers: customer renamed | 614 | 743 | 1085 | 1474 |
| one big document: one order's total | 1214 | 1609 | 2416 | 3215 |
| group, 100 groups: total changed | 3045 | 3705 | 5053 | 6322 |
| group, n/10 groups: total changed | 2915 | 3199 | 5414 | 8916 |
| top 10: a top row leaves | 831 | 866 | 925 | 1092 |
| max: maximum deleted | 237 | 241 | 278 | 293 |
| distinct: key changed | 1338 | 2051 | 2822 | 3873 |
| join() of a group's texts: name changed | 4513 | 27264 | 394805 | 7688098 |
| share of total: total changed | 4510 | 60285 | 776482 | 8850922 |
| per-minute window, log: event appended | 165 | 148 | 156 | 186 |
| join of two logs: payment appended | 2576 | 3824 | 5526 | 7629 |
| join of two logs: order appended | 1218 | 1417 | 1625 | 2047 |
| join of two logs in a time, 3 keys: payment appended | 409 | 467 | 529 | 601 |
| join of two logs in a time, 3 keys: order appended | 4532 | 6004 | 6443 | 7766 |
| sessions, log: event appended | 713 | 630 | 759 | 802 |
| sessions per user, log: event appended | 9017 | 10522 | 9070 | 15950 |

## Where the claim does not hold

**The time is in proportion to the data, at every change.**

| query | 1k | 1M | against a single run at 1M | why |
|---|---|---|---|---|
| `total / sum(orders.total)` | 3.8 ms | 8.7 s | 8x slower | Every row really changes, so the result is as large as the data. But the changed sum is applied row by row: each row looks up its values through a hashed memo, is noted in an ordered set and gets an entry of a change tree. A single run does the division as one column. |
| `join(value.name, ",")` per group | 60 µs | 81 ms | 0.05x | The same default rule, once per group: a change costs its group, here n/100 rows. 100 changed rows touch about 100 groups and cost 7.7 s, 4x a single run. |

In a callgrind profile at 10k rows the row-by-row recompute is most of a
share-of-total step. That is no small fix: it wants the walk to take a column of
rows when one broadcast value changes. `join` wants a rule.

`sessions` was in this table with 1.8 s a change at 1M (5x a single run). Its
rule keeps the elements in order of time and each session's ends, and an element
that comes or goes reads only what is next to it: now 29 µs.

**Once, after the first step.** The first change can cost in proportion to the
data: at 1M rows 186 ms for a payment (join of two logs), 23 ms for an inserted
order (nested), 6 ms for the per-minute window. Most of this is not the engine's
work: under jemalloc (`LD_PRELOAD`) the same three take 0.19, 0.27 and 0.2 ms.
The first step frees millions of small values, and glibc sorts its free lists
during the allocations that follow. What stays under jemalloc: 2 ms for a
renamed customer and 1 ms for a moved order, probably lists that are held as an
array until their first change turns them into a tree (`change::Rows`).

| case | 1k | 10k | 100k | 1M |
|---|---|---|---|---|
| filter, keyed: total changed | 52.0 | 72.5 | 78.8 | 113 |
| filter, log: appended | 22.1 | 52.5 | 68.9 | 84.8 |
| nested customers: order inserted | 217 | 330 | 2220 | 22748 |
| nested customers: order moved | 230 | 520 | 1272 | 1921 |
| nested customers: customer renamed | 200 | 488 | 1987 | 3187 |
| one big document: one order's total | 18.5 | 35.3 | 57.0 | 52.7 |
| group, 100 groups: total changed | 148 | 154 | 226 | 236 |
| group, n/10 groups: total changed | 159 | 160 | 234 | 2090 |
| top 10: a top row leaves | 115 | 125 | 178 | 264 |
| max: maximum deleted | 36.7 | 45.8 | 145 | 152 |
| distinct: key changed | 16.4 | 21.7 | 23.1 | 22.6 |
| join() of a group's texts: name changed | 157 | 465 | 5537 | 70998 |
| share of total: total changed | 5256 | 55360 | 739028 | 9157521 |
| per-minute window, log: event appended | 233 | 108 | 515 | 6435 |
| join of two logs: payment appended | 138 | 958 | 25783 | 185925 |
| join of two logs: order appended | 137 | 489 | 902 | 1192 |
| join of two logs in a time, 3 keys: payment appended | 55.3 | 1606 | 26452 | 50736 |
| join of two logs in a time, 3 keys: order appended | 159 | 197 | 212 | 226 |
| sessions, log: event appended | 65.1 | 134 | 163 | 268 |
| sessions per user, log: event appended | 291 | 302 | 309 | 600 |

(For `share of total` and `join()` these are just their usual cost. The table is
under glibc.)

**Grows, but far less than the data.** Over 1000x the rows: `distinct` 18 to
38 µs, an order moved between customers 116 to 195 µs, a payment appended 33 to
70 µs, 100 groups 52 to 71 µs. That is what deeper trees and colder caches give.
A step of 100 rows grows by up to 4x (an order moved: 6 ms to 25 ms).

**Outliers.** The worst of the ~200 payments appended at 1M took 49 to 171 ms
across runs, against a median of 70 µs. It is the same allocator work: the slow
steps are the second to fourth after the first, all in user time with no page
faults, and under jemalloc no step of the run takes over 1 ms (worst 0.16 ms,
against glibc's 114 ms). Making `nq` use jemalloc would be a new dependency; it
is not done.

## First step against a single run (ms of CPU)

| case | 1k | 10k | 100k | 1M |
|---|---|---|---|---|
| filter, keyed | 3.76 / 0.88 | 44 / 9.02 | 522 / 103 | 5927 / 1079 |
| filter, log | 2.21 / 0.42 | 31 / 3.81 | 450 / 47 | 5219 / 623 |
| nested customers | 4.62 / 1.11 | 52 / 12 | 620 / 172 | 7018 / 2233 |
| one big document | 2.31 / 0.94 | 23 / 8.74 | 289 / 101 | 2971 / 1048 |
| group, 100 groups | 4.61 / 0.97 | 38 / 9.85 | 611 / 150 | 9241 / 1608 |
| group, n/10 groups | 3.86 / 0.74 | 43 / 7.90 | 598 / 170 | 5414 / 1698 |
| top 10 | 1.84 / 0.50 | 19 / 3.79 | 240 / 47 | 2629 / 472 |
| max | 1.42 / 0.30 | 14 / 2.73 | 158 / 31 | 1680 / 323 |
| distinct | 2.09 / 0.33 | 20 / 2.99 | 219 / 33 | 2296 / 362 |
| join() of a group's texts | 3.19 / 1.12 | 32 / 12 | 480 / 165 | 6177 / 1714 |
| share of total | 2.39 / 0.88 | 19 / 8.77 | 276 / 112 | 2734 / 1094 |
| per-minute window, log | 1.32 / 0.79 | 12 / 7.52 | 166 / 94 | 1922 / 1006 |
| join of two logs | 11 / 1.46 | 145 / 19 | 1770 / 301 | 18284 / 3749 |
| join of two logs in a time, 3 keys | 30 / 2.56 | 377 / 25 | 4041 / 289 | 44144 / 2994 |
| sessions, log | 2.13 / 0.23 | 23 / 2.51 | 229 / 34 | 2430 / 333 |
| sessions per user, log | 40 / 3.19 | 87 / 9.07 | 791 / 113 | 10462 / 916 |

The single run is the executor with the rewrites a session makes. The first step
takes 2x to 15x as long (the most for the join bounded in time), and grows with the data as it does: besides the result
it builds what later changes look up, as persistent trees filled one row at a
time. For the filtered log at 100k, about half of the first step's instructions
are those inserts, though that query keeps nothing: the result itself is built that
way to be given as a change. (A follow that asks for rows, as `nq` does, is not
what is measured here.)

## Memory (entries kept / MB)

| case | 1k | 10k | 100k | 1M |
|---|---|---|---|---|
| filter, keyed | 1000 / 0.1 | 10000 / 1.3 | 100000 / 13.4 | 1000000 / 134.9 |
| filter, log | 0 / 0.0 | 0 / 0.0 | 0 / 0.0 | 0 / 0.0 |
| nested customers | 3802 / 0.4 | 25402 / 2.5 | 241402 / 24.0 | 2401402 / 241.8 |
| one big document | 2002 / 0.2 | 20002 / 1.6 | 200002 / 16.3 | 2000002 / 164.8 |
| group, 100 groups | 2300 / 0.2 | 20300 / 1.9 | 200300 / 18.3 | 2000300 / 184.8 |
| group, n/10 groups | 2300 / 0.2 | 23000 / 2.5 | 230000 / 25.0 | 2300000 / 252.8 |
| top 10 | 3001 / 0.2 | 30001 / 2.3 | 300001 / 23.4 | 3000001 / 238.5 |
| max | 598 / 0.1 | 18598 / 1.8 | 198598 / 19.1 | 1998598 / 194.6 |
| distinct | 2150 / 0.2 | 20150 / 1.8 | 200150 / 18.4 | 2000150 / 185.7 |
| join() of a group's texts | 2100 / 0.2 | 20100 / 1.8 | 200100 / 18.3 | 2000100 / 184.7 |
| share of total | 1001 / 0.1 | 10001 / 1.3 | 100001 / 13.4 | 1000001 / 134.9 |
| per-minute window, log | 116 / 0.0 | 716 / 0.1 | 6716 / 1.3 | 66716 / 12.9 |
| join of two logs | 8505 / 0.9 | 53505 / 5.7 | 503505 / 54.1 | 5003505 / 541.9 |
| join of two logs in a time, 3 keys | 8506 / 1.1 | 53506 / 6.8 | 503506 / 63.9 | 5003506 / 638.1 |
| sessions, log | 3438 / 0.3 | 21618 / 1.7 | 203418 / 15.7 | 2021418 / 157.4 |
| sessions per user, log | 8103 / 0.8 | 36505 / 3.0 | 324505 / 25.8 | 3204505 / 256.0 |

Entries and bytes are the view's own count of its tables and kept source rows,
not the process's memory. A kept row costs about 100 to 135 bytes per table it
is in. A filtered log keeps nothing. A per-minute window keeps its groups (the
result is current, so no minute is ever finished). A join of two logs keeps
both sides and what each row matched: 5M entries and 542 MB for two logs of
1M rows each.
`sessions` keeps each element's place in time beside the source's row, twice the
entries the default rule kept (157 MB against 67 MB at 1M).

## What the numbers say

For filters, projections, lookups between tables, groups, top-k, `max`,
`distinct`, windows, sessions and equality joins, a change costs between 6 and 220 µs
from 1k rows to 1M, against 0.3 to 4 s to run the query again at 1M. That holds
also where the change is awkward: a row leaving the top ten, the maximum
deleted, one field deep in a large document. It does not hold where the query
has no rule (`join`), which then costs more than running again, nor
where one change alters every row, where the output alone is as large as the
data but we take 8x longer to make it than a single run does. The price is the
first step (2x to 15x a single run) and memory in proportion to the data for
every query but a filter or projection of a log. Next, by what these numbers
show: a column path for a broadcast value that changes, a rule for `join`, and
filling the first step's trees in bulk.

## A join of two logs bounded in time

`orders.{id, t: ts, o: k, x: count(pays[k = o and ts < add_seconds(t, -60) and ts > add_seconds(t, -120)])}`, rows
every 10 s, the match by `k` alone. Before, the match gave each order every payment of its key and the filter then
looked at their times; now the match takes the bounds (STREAMING_ENGINE.md, section 4). CPU seconds and peak resident
memory of `nq`: a single run, `run --once` of a view, and of the same with `final: true`, under 8 GB of address space
and at most 150 s. The join rows of the tables above are this query as a view.

| rows a side, keys | | single run | follow | follow, final |
|---|---|---|---|---|
| 2,000, 3 | before | 0.50 s, 445 MB | 9.3 s, 1.4 GB | 23 s, 2.0 GB |
| | now | 0.01 s, 18 MB | 0.08 s, 31 MB | 0.59 s, 35 MB |
| 20,000, 3 | before | over 8 GB | over 8 GB | over 8 GB |
| | now | 0.10 s, 31 MB | 0.89 s, 180 MB | 2 to 8 s, 90 MB |
| 200,000, 3 | before | over 8 GB | over 8 GB | over 8 GB |
| | now | 3.3 s, 126 MB | 14 s, 1.6 GB | 33 s, 112 MB |
| 2,000, 1000 | before | 0.01 s, 17 MB | 0.07 s, 29 MB | 0.25 s, 33 MB |
| | now | 0.01 s, 17 MB | 0.10 s, 25 MB | 0.16 s, 27 MB |
| 20,000, 1000 | before | 0.21 s, 63 MB | 3.6 s, 404 MB | 3.6 s, 69 MB |
| | now | 0.11 s, 28 MB | 0.74 s, 113 MB | 1.9 s, 51 MB |
| 200,000, 1000 | before | 16 s, 471 MB | over 8 GB | 45 s, 193 MB |
| | now | 3.8 s, 116 MB | 8.7 s, 988 MB | 17 s, 62 MB |

A final view's time varies from run to run, four times over in the case marked,
with how the two files are read in turns; I did not profile that.

The figures above are of sources without links. Until 2026-12-27 no bounds were taken where the rows were reached by
a link (which `pays` names inside `orders.{…}` when `nq.yaml` declares `orders.pays`), nor where a bound was
`add_seconds(t, -60)` and the match was made from such a link's rows. With the link, rows one a second, 3 keys, 20,000 a
side (`tools/streaming/join_memory.py`, wall time, shared 4-core machine):

| | single run | follow, final |
|---|---|---|
| `count(pays[…])` over the link | 0.3 s, 77 MB | 5 to 11 s, 75 MB |
| the same with `k = o.k and`, or `orders.{o: k, …}` | 0.4 s, 99 MB | 8 to 19 s, 92 MB |
| `ts >= o.ts and ts < add(o.ts, "2 minutes")`, 40 payments an order | 0.9 s, 195 MB | 18 to 30 s, 166 MB |

A followed run's time depends on which file is read first: a payment that comes after its orders is taken one pair at a
time, about 20 to 80 µs each. A file of lines now gives at most 1,024 rows a commit, so a step holds less: 207 to 511 MB
became 75 to 166 MB. Gathering 2M rows before the first result holds 470 MB where it held 380 MB.

A view that is not final keeps both logs, the match's index and every row of the result, about 4 KB an order and its
payment: it grows with the rows, not with their pairs. A changed row costs the rows within its bounds: 17 µs for a
payment and 130 µs for an order, from 1k rows to 1M. That is so where the logs keep step. A row that comes late walks
the donors from its time on, as far as the widest window reaches; where the bounds are on one side only, or are of
text, there is no such reach, and it walks every donor on that side.

Where no bound helps (`x: pays`, or a predicate that is no comparison with the donor), the result holds what it holds;
a single run of a filtered one still never holds more than a run of about 100,000 pairs beside what passes. A view
does: its first step builds each donor's whole list before the filter reads it.

A step's time also multiplied with each further step above a match, as whether a list is an error was asked on every
way to it. It is kept per step now: with ten filters over a match, grouped and followed, 0.16 s became 0.02 s.

## Found while measuring

Three things, fixed on this branch:

- **Wrong result.** A first step given nothing gave the result of an empty
  source where later rows could be taken as columns. `follow` always gives the
  first rows, so it was not affected. It did affect the old
  `maintain_rules_bench`: its "17 µs as columns against 31 walked" for an
  appended row into a group compared an empty view with a full one. Measured
  again, over a log grouped into 1000 keys at 1M rows: 14.6 µs as columns,
  27.5 walked.
- The first change after the first step freed the first step's result, which
  the view still held: 148 ms for a filter at 1M, now 0.1 ms.
- The same for the first rows of a kept source: a payment's first change went
  from 650 to 186 ms.
