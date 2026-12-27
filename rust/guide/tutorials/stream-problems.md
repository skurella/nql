---
title: Three stream processing problems
summary: Windows, sessions and account takeover as plain queries, with late rows and nq.yaml.
order: 9
---

# Three stream processing problems

Problems that stream processors solve with windows, timers and state of your own. In `nq` each
is a query over lists, and what is late is a [fact of the source](../docs/event-time.md). The
data and `nq.yaml` of these and four more (top ten per hour, an SLA alert, currency conversion,
customer documents) are in [`rust/examples/streaming/`](../../examples/streaming).

## Clicks per five minutes

Count each user's clicks and revenue in windows of five minutes. A window is a group key:

```nql
group(clicks, by: {user, start: truncate(ts, "5 minutes")})
  .{user, start, n: count(value), revenue: sum(value.price)}
```

Clicks arrive out of order. `lateness: 30s` in `nq.yaml` says which count:

```console
$ nq 'per_window[start = "2026-03-01 10:15:00"::timestamp]' --config streaming/clicks-per-window/nq.yaml -t ndjson
{"user":"ann","start":"2026-03-01T10:15:00Z","n":5,"revenue":104}
{"user":"bob","start":"2026-03-01T10:15:00Z","n":9,"revenue":166}
{"user":"cy","start":"2026-03-01T10:15:00Z","n":2,"revenue":0}
clicks: set aside 5 rows late
```

## Sessions

A user's clicks, split where 30 minutes pass without one, with the pages in order and whether
the cart was abandoned. `sessions` gives each session's `start`, `end` and its rows as `value`:

```nql
flatten(group(clicks, by: {user}).(
  sessions(value, at: ts, gap: "30 minutes").{user, start, end,
    pages: count(value), path: value.url,
    purchased: any(value.url = "/checkout/done"),
    abandoned: any(value.url = "/cart") and not any(value.url = "/checkout/done")}))
```

```console
$ nq 'sessions[user = "ann"]' --config streaming/sessions/nq.yaml -t ndjson
{"user":"ann","start":"2026-03-01T10:00:00Z","end":"2026-03-01T10:07:20Z","pages":4,"path":["/","/film/1","/cart","/checkout/done"],"purchased":true,"abandoned":false}
{"user":"ann","start":"2026-03-01T11:23:20Z","end":"2026-03-01T11:28:28Z","pages":3,"path":["/","/film/2","/cart"],"purchased":false,"abandoned":true}
{"user":"ann","start":"2026-03-01T13:20:00Z","end":"2026-03-01T13:20:00Z","pages":1,"path":["/"],"purchased":false,"abandoned":false}
clicks: set aside 1 row late
```

A late click can join two sessions into one, so a followed view changes rows it has given. A
group by user alone is never closed, so this view cannot be `final: true` yet.

## Account takeover

A successful login after at least three failures in ten minutes, with no success in between.
There is nothing to match patterns with: count the failures behind each success.

```nql
(logins[ok].(s => s.{user, at: ts,
    since: max(logins[user = s.user and ok and ts < s.ts and ts >= add(s.ts, "-10 minutes")].ts)
           ?? add(s.ts, "-10 minutes"),
    fails: count(logins[user = s.user and not ok and ts >= since and ts < s.ts])}))
[fails >= 3].{user, at, fails}
```

```console
$ nq takeovers --config streaming/account-takeover/nq.yaml -t ndjson
{"user":"ann","at":"2026-03-01T10:03:00Z","fails":3}
{"user":"bob","at":"2026-03-01T10:05:00Z","fails":5}
{"user":"gus","at":"2026-03-01T10:21:40Z","fails":3}
logins: set aside 4 rows late
```

## Keeping them current

Each `nq.yaml` has a view, so `nq run` keeps the answer as rows arrive, and `explain` says what
that keeps:

```console
$ nq explain --follow takeovers --config streaming/account-takeover/nq.yaml
gives    rows that come, change and go
keeps    grows with the input  a running total, for count(logins[user = s.user and not ok and ts >= since and ts < s.ts])
         grows with the input  one value, for max(logins[user = s.user and ok and ts < s.ts and ts >= add(s.ts, "-10 minutes"…
         grows with the input  the rows matched by key, for [user = s.user and not ok and ts >= since and ts < s.ts]
         grows with the input  the rows matched by key, for [user = s.user and ok and ts < s.ts and ts >= add(s.ts, "-10 minutes")]
final    when the watermarks pass `ts` of its row of logins
         with --final, what is kept for a row goes when it is given
         a row of logins looks at logins before `ts`
kept     every row of logins: nothing bounds its ts from below, so a later row may look at it
follows  logins as rows are appended; its rows are kept
```

Here that is every login, though no filter looks back further than ten minutes.

## Each answer once

`final: true` on a view, or `--final`, gives each row once, when
[nothing that can still come would change it](../docs/event-time.md#final-rows), and then drops
what it needed. A window is final when the watermark passes its end; a row matched against
another source, when the watermarks pass the latest time a match can have.

```console
$ nq explain --follow --final per_window --config streaming/clicks-per-window/nq.yaml
gives    rows that only come, each once, when it is final
keeps    grows with the number of open `{user, start: truncate(ts, "5 minutes")}`  a running total, for count(value)
         grows with the number of open `{user, start: truncate(ts, "5 minutes")}`  a running total, for sum(value.price)
         grows with the number of open `{user, start: truncate(ts, "5 minutes")}`  the groups' keys, for group(clicks, by: {user, start: truncate(ts, "5 minutes")})
final    when the watermarks pass the end of its window, `truncate(ts, "5 minutes")`
         with --final, what is kept for a row goes when it is given
follows  clicks as rows are appended; no rows are kept
```

All but the customer documents can be final; a session is, once the watermark passes its last
row by the gap. For account takeover, the count's own filter has to
say how far back it looks, `ts >= add(s.ts, "-10 minutes") and ts >= since`: `since` is not
read as a bound, and without one every login is kept.
