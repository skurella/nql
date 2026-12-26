---
title: A repository as a database
summary: Ask who, what and when of a git history, find hot files, follow parents and join deploys.
order: 2
---

# A repository as a database

The `project` repository in [`rust/examples/`](../../examples) is a small URL shortener with
thirteen commits, made by `./make-project.sh`.

```console
$ nq schema project
it, project
  path        text
  branch      text?
  head      → commit?
  commits   → list(commit)
  branches  → list(ref)
  tags      → list(tag)
  files     → list(file)

commit
  sha             text
  short           text
  summary         text
  message         text
  author          {name: text, email: text, time: timestamp}
  committer       {name: text, email: text, time: timestamp}
  parent_count    int
  parents       → list(commit)
  files         → list(file)
  changes       → list(change)

ref
  name      text
  sha       text
  commit  → commit

tag
  name       text
  sha        text
  message    text?
  commit   → commit?

file
  path         text
  name         text
  extension    text?
  size         int
  mode         text
  kind         text
  sha          text
  text       → text?
  bytes      → bytes?
  lines      → list({number: int, text: text})

change
  commit_sha    text
  path          text
  old_path      text?
  status        text
  added         int?
  deleted       int?
  file        → file?
```

A `→` marks a link: a commit's `parents`, its `changes`, a tag's `commit`. A link is read
only when a query names it.

## Who, what, when

```console
$ nq 'commits[:4].{short, who: author.name, summary}' project -t table
short    who         summary
───────  ──────────  ──────────────────────────────────────
5172300  Maya Chen   Fix a slug collision: eight characters
1a621f4  Tom Okafor  Allow 120 requests a minute
240f9c2  Priya Nair  Limit how often a client may ask
40f9cdf  Maya Chen   Add links with a function
$ nq 'group(commits, by: {who: author.name}, into: {commits: count(it), last: max(author.time)})' project -t table
who         commits  last
──────────  ───────  ────────────────────
Maya Chen         4  2026-10-02T09:30:00Z
Tom Okafor        5  2026-09-25T17:02:00Z
Priya Nair        4  2026-09-23T03:45:00Z
```

Times are in UTC. A text literal next to a time is read as one:

```console
$ nq 'commits[author.time > "2026-09-20"].{short, summary}' project
[
  {"short": "5172300", "summary": "Fix a slug collision: eight characters"},
  {"short": "1a621f4", "summary": "Allow 120 requests a minute"},
  {"short": "240f9c2", "summary": "Limit how often a client may ask"}
]
```

Which commits touched a file? `changes.path` is a list per commit, so ask with `any`:

```console
$ nq 'commits[any(changes.path = "tinylink/limits.py")].{short, summary}' project
[
  {"short": "1a621f4", "summary": "Allow 120 requests a minute"},
  {"short": "240f9c2", "summary": "Limit how often a client may ask"}
]
```

In shell terms this is `git log -- tinylink/limits.py`, but the answer is data.

## Hot files

Every commit has a list of changes. Flatten them into one list and group by path:

```console
$ nq 'group(flatten(commits.changes), by: {path}, into: {times: count(it), added: sum(added), deleted: sum(deleted)}) | sort(it, by: {times: desc(times), path})[:6]' project -t table
path                   times  added  deleted
─────────────────────  ─────  ─────  ───────
README.md                  2      5        0
metrics.py                 2     22        0
server.py                  2     17        1
tests/test_metrics.py      2     16        0
tests/test_shorten.py      2      6        1
tinylink/limits.py         2     12        1
```

`added` is null for a binary file, and `sum` skips it. A renamed file counts under both
names: this is per path, not per file.

The files as they are now, with their lines:

```console
$ nq 'sort(files, by: desc(count(lines)))[:3].{path, lines: count(lines)}' project
[
  {"path": "tinylink/store.py", "lines": 18},
  {"path": "tinylink/server.py", "lines": 16},
  {"path": "tinylink/limits.py", "lines": 11}
]
$ nq 'files[path = "tinylink/limits.py"].lines[contains(text, "PER_MINUTE")]' project
[
  [
    {"number": 3, "text": "PER_MINUTE = 120"},
    {"number": 11, "text": "    return len(recent) < PER_MINUTE"}
  ]
]
```

The last result is a list of lists, one list of lines per file.

## Follow parents

```console
$ nq 'commits[parent_count > 1].{short, summary, parents: parents.summary}' project
[
  {
    "short": "46b038e",
    "summary": "Merge the hit counts",
    "parents": ["Move the code into a package", "Test the hit counts"]
  }
]
$ nq 'recurse(tags[name = "v1.0.0"].commit!, c => c.parents) | count(it)' project
12
```

[`recurse`](../docs/recursion.md) walks the history. `tags[name = "v1.0.0"].commit` is
optional, since a tag may point at something other than a commit, so `!`.

What went into `v1.0.0` since `v0.2.0`? Take the commits reachable from the newer tag and
drop those reachable from the older:

```console
$ nq 'recurse(tags[name = "v1.0.0"].commit!, c => c.parents)[not any(recurse(tags[name = "v0.2.0"].commit!, c => c.parents).short = short)].summary' project
["Allow 120 requests a minute", "Limit how often a client may ask"]
```

## Tags and deploys

A list of deploys sits in `deploys.json`. The `nq.yaml` next to the repository calls the
repository `repo` and links tags to deploys by version:

```yaml
# nq.yaml
sources:
  repo: {package: git, path: project}
  deploys: {path: deploys.json, infer: true}
links:
  repo.tags.deploys: {to: deploys, on: {name: version}}
  repo.commit.deploys: {to: deploys, on: {sha: sha}}
```

With it, a query needs no input, and a tag has deploys:

```console
$ nq 'repo.tags.{name, summary: commit.summary, production: deploys[env = "production"].{at, ok}}'
[
  {"name": "v0.1.0", "summary": "Test the slugs", "production": []},
  {
    "name": "v0.2.0",
    "summary": "Add links with a function",
    "production": [{"at": "2026-09-18T12:00:00Z", "ok": true}]
  },
  {
    "name": "v1.0.0",
    "summary": "Allow 120 requests a minute",
    "production": [
      {"at": "2026-09-28T10:05:00Z", "ok": false},
      {"at": "2026-09-28T13:40:00Z", "ok": true}
    ]
  },
  {"name": "v1.0.1", "summary": "Fix a slug collision: eight characters", "production": []}
]
$ nq 'repo.commits[any(deploys.env = "production")].{short, summary, by: author.name}'
[
  {"short": "1a621f4", "summary": "Allow 120 requests a minute", "by": "Tom Okafor"},
  {"short": "40f9cdf", "summary": "Add links with a function", "by": "Maya Chen"}
]
```

## Next

- [The git package](../docs/git.md): every record and option.
- [Join a repository, a database and a file](across.md).
