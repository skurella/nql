# Clicks and revenue per user per 5 minutes

A window is a group key: `truncate(ts, "5 minutes")`.
`lateness: 30s` drops rows more than 30 s behind the newest one seen.

    nq per_window
    nq run            # keeps out.ndjson current
