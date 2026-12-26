# Account takeover: a success after three failures in ten minutes

For each successful login, count the user's failures since the last success,
at most ten minutes back. No grouping, so an alert is final once the
watermark passes it.

    nq takeovers
