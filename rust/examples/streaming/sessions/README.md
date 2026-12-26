# Sessions: a user's clicks with no pause over 30 minutes

`sessions(xs, at: ts, gap: "30 minutes")` gives each session's `start`, `end`
and its rows as `value`, in the order of `ts`.
`abandoned` is a cart without a purchase.

    nq sessions
