---
type: language
title: "Distinct"
summary: "`T.distinct(fields)` is sugar for a `group` that keeps only its key."
status: planned
---

# Distinct

`.distinct(fields)` is syntactic sugar for a `group` that immediately projects away the `value` field:

```
T.distinct(key)
-- equivalent to:
group(T, by: {key}).{key}
```

Multiple fields are comma-separated:

```
T.distinct(name, category)
-- equivalent to:
group(T, by: {name, category}).{name, category}
```

Omitting the argument is equivalent to all fields:

```
T.distinct()
-- equivalent to:
group(T).{*}
```

Without the sugar, [`group`](group.md) already finds distinct rows:
`group(T)` has one row per distinct row of `T`.
