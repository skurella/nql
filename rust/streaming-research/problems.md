# Seven problems, solved with nq

The problems of a book's chapter on stream processing. Each is in
[`examples/streaming/`](../examples/streaming/) with its data, and
[`crates/nq/tests/problems/`](../crates/nq/tests/problems/main.rs) runs it once
over the files, followed while they grow in random pieces, and killed and
started again, against a result worked out in plain Rust.

All seven work and the three runs agree. The restart runs pass today because
files are read again from the start; they say nothing about saved state until
it is there. `final: true` is not in this branch: its tests are marked ignored.
By hand, against the branch that adds it (`s-time` at 77d9f2d), five of the six
others gave their final rows; sessions could not be tried there (no `sessions`)
and is expected to be refused.

Since then: `final: true` gives all of them their final rows, sessions included,
state survives restarts, and `sessions` has a rule of its own. A bound written as
`ts >= add(o.ts, "-10 minutes")` lets rows be forgotten under `final: true`; the
takeover query still keeps every login, since its lower bound, `since`, is worked
out from other logins. The rest reads as it did then.

## Verdict

| Problem | Query | What is missing |
| --- | --- | --- |
| Windows per user | one `group` | nothing |
| Top 10 per hour | `group` in `group`, `sort`, `[:10]` | nothing |
| Sessions | `sessions(…)`, added here | knowing when a session is final |
| Shipping SLA | nested filter, `count(…) = 0` | `final: true` for the alert |
| Payments in EUR | filter, `sort`, `[0]` | nothing needed; state could be smaller |
| Account takeover | the logins matched with themselves | state that forgets |
| Customer 360 | the document's shape, plus `links:` | nothing |

No new syntax was needed. One function was: `sessions`.

## The queries

Late rows, lateness and event time are facts of the source in `nq.yaml`, never
part of a query.

```
# windows
group(clicks, by: {user, start: truncate(ts, "5 minutes")})
  .{user, start, n: count(value), revenue: sum(value.price)}

# top pages
group(clicks, by: {hour: truncate(ts, "hour")}).{hour,
  top: sort(group(value, by: {url}).{url, n: count(value)}, by: {n: desc(n), url})[:10]}

# sessions
flatten(group(clicks, by: {user}).(
  sessions(value, at: ts, gap: "30 minutes").{user, start, end,
    pages: count(value), path: value.url,
    purchased: any(value.url = "/checkout/done"),
    abandoned: any(value.url = "/cart") and not any(value.url = "/checkout/done")}))

# shipping: sla, then late_orders and daily over it
orders.(o => o.{id, customer_id, warehouse, ts,
  shipped: shipments[order_id = o.id and ts >= o.ts and ts < add(o.ts, "24 hours")]})
sla[count(shipped) = 0].{id, customer_id, ts}
group(sla.{warehouse, day: truncate(ts, "day"), on_time: count(shipped) > 0}, by: {warehouse, day})
  .{warehouse, day, orders: count(value), on_time: count(value[on_time])}

# payments
payments.(p => p.{id, ts, currency, amount,
  rate: sort(rates[currency = p.currency and ts <= p.ts], by: desc(ts))[0].rate,
  eur: amount * rate})

# account takeover
(logins[ok].(s => s.{user, at: ts,
    since: max(logins[user = s.user and ok and ts < s.ts and ts >= add(s.ts, "-10 minutes")].ts)
           ?? add(s.ts, "-10 minutes"),
    fails: count(logins[user = s.user and not ok and ts >= since and ts < s.ts])}))
[fails >= 3].{user, at, fails}

# customer 360, with links: customers.orders and orders.items
customers.{id, name, email,
  orders: orders.{id, status, items: items.{sku, qty, price}, total: sum(items.(qty * price))},
  lifetime_value: sum(orders.total)}
```

## Wishes

Each with the query as it is, as I wish it were, the smallest addition, and
whether configuration could do it. In order of weight.

### 1. A session is never final

- **Is:** the sessions query above. It keeps every click forever, computes all
  of a user's sessions again at each click, and `final: true` cannot give a
  session once, since a `group` by `user` never closes.
- **Wish:** the same query, with each session given once when the watermark
  passes `end + gap`.
- **Smallest addition:** no language change. A rule of the engine: the list
  `sessions(…, at: <event time>, gap:)` gives has final elements, also under
  `group` and `flatten`; then the clicks of a final session are forgotten.
  Without this the abandoned-cart mail, the reason for the problem, cannot be
  sent.
- **Configuration:** no.

The same holds for any `group` by a key that is no window: the rows of
`flatten(group(logins, by: {user}).(…))` can each be final although the group
never is. The refusal then advises to "group by a window of ts too", which
would change the answer at every window's edge.

### 2. Matching a table with itself never forgets

- **Is:** the takeover query. It is clear, correct and final at the right
  moment, but keeps every login, although no filter reaches further back than
  ten minutes.
- **Wish:** the same query, keeping ten minutes.
- **Smallest addition:** the engine reads the lower bound
  `ts >= add(s.ts, "-10 minutes")` as it reads the upper one, and drops older
  rows. No `match` function: this pattern does not need one. A longer sequence
  (cart, then payment failure, then leaving) would read badly, but none of the
  seven asks for it.
- **Configuration:** a `keep: 1h` on a source could bound it, but it would
  change the answer of any query that looks further back, so the bound is
  better read from the query.

The same bound would let the shipping query forget shipments, and the payments
query old rates (all but each currency's newest).

### 3. As-of join: the newest row at or before

- **Is:** `sort(rates[currency = p.currency and ts <= p.ts], by: desc(ts))[0].rate`
- **Wish:** nothing. It is one line, a payment with no rate gets null, and a
  rate that arrives late corrects what it touches.
- **If it recurs:** configuration, not a function: a link that is as of a
  time, `payments.rate: {to: rates, on: {currency: currency}, as_of: {ts: ts},
  one: true}`, so the query is `payments.{id, eur: amount * rate.rate}`.
  A function `latest(xs, by: ts)` would only shorten `sort(…)[0]` by a few
  characters.
- A rates topic that goes quiet holds every final payment back; `idle:` is the
  setting for it.

### 4. Alerts need `final: true`

`sla[count(shipped) = 0]` is "not shipped yet": an order appears the moment it
is paid and leaves when shipped. The alert wants it once, after 24 hours.
`final: true` is that, and configuration is the right place. It means one
query cannot serve both the dashboard and the alert from one view; two views
can.

### Not wished

- Window functions: `truncate` and `windows` as group keys are enough. The
  one repetition is the window's end, `add(start, "5 minutes")`.
- Top-N, document building, outer joins, timers: ordinary NQL.

## `sessions`

`sessions(xs, at: ts, gap: "30 minutes")` gives a list of
`{start, end, value}`, as `group` gives `{…, value}`:

- the elements of `value` are whole and in the order of `at`, so a path needs
  no `sort`;
- `end` is the last element's time, not that plus the gap;
- a pause of exactly the gap does not split, one longer does;
- `gap` is a length of time written in the query, `at` a time that is never
  null.

A list of lists was the other choice. It is smaller, but `start` and `end`
would be `min(ts)` and `max(ts)` each time, and `.{…}` over a list of lists
reads badly. The function is kept current by computing a user's sessions again
when that user's rows change.

## Annoyances, as a user

1. `x.{…}[cond]` filters inside each row, so both alert queries need
   `(x.{…})[cond]`. The message says so, but it is the first thing one writes.
2. `orders.{o: it, …}` leaves a field `o` in the result, to be projected away.
   `orders.(o => o.{…})` does not, and should be what the guide shows.
3. A field that shadows the one it reads, `rate: max(rate), eur: amount *
   max(rate)`, fails with "aggregate 'max' operand has nothing to fold beneath
   the enclosing context", which does not say that `rate` is now the sibling.
4. A wrong value in a log of changes says `expected a value of the column's
   type, found String("9.50")`: no field, no type, and Rust's spelling.
5. "set aside 2 rows late" is counted for each use of a source: a query that
   reads `logins` three times says 12 where 4 were late.
6. A filter on a file without a type fails ("filter predicate is a dynamic
   value"); with `nq.yaml` the whole row type has to be written to give one
   field a time.
7. `nq explain --follow` calls what `sessions` keeps "a running total".
8. Nothing is forgotten without `final: true`, also for windows long past.
9. `nq functions sessions` shows `[at: ts]`, as if it could be left out: a
   required argument by name has no spelling there.
