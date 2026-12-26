---
title: Git repositories
summary: Query commits, files, tags and changes of a repository.
order: 35
section: Sources
---

# Git repositories

```console
$ nq 'commits[:3].{short, author: author.name, summary}' project -t table
short    author      summary
───────  ──────────  ──────────────────────────────────────
5172300  Maya Chen   Fix a slug collision: eight characters
1a621f4  Tom Okafor  Allow 120 requests a minute
240f9c2  Priya Nair  Limit how often a client may ask
```

A directory with `.git`, a bare repository, or `git:DIR` for any directory
inside one. `rev` chooses where commits and files are read from, `HEAD` by
default.

```console
$ nq 'count(commits)' 'project?rev=v0.1.0'
4
$ nq 'head.{short, summary}' git:project/tests
{"short": "5172300", "summary": "Fix a slug collision: eight characters"}
```

## What is in it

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

| Field | |
| --- | --- |
| `head` | the checked-out commit, whatever `rev` says; for the rev's commit use `commits[0]` |
| `branch`, `path` | the checked-out branch, and the repository's directory |
| `commits` | history from `rev`, latest first, as `git log` |
| `branches`, `tags` | refs; `commit` follows them |
| `files` | the files of `rev` |

A commit's `parents`, `files` and `changes` are links, as are a file's `text`,
`bytes` and `lines`.

```console
$ nq 'head!.changes.{path, status, added, deleted}' project -t table
path                   status    added  deleted
─────────────────────  ────────  ─────  ───────
tests/test_shorten.py  modified      1        1
tinylink/shorten.py    modified      1        1
```

`changes` compares a commit with its first parent and finds renames. `recurse`
walks the history along `parents`. `files` of a commit is its whole tree.

## Types

The types are the standard ones: `text`, `int`, `bytes`, `timestamp`. Times are
in UTC, so the author's time zone is not kept.

## What is pushed down

The fields used, so an unused `author` is not decoded, and a limit on `commits`,
so `commits[:3]` reads three commits. Filters are done by NQL: a filter on
`author` reads the whole history.

```console
$ nq explain 'commits[:3].{short, n: count(changes)}' project
read       commits of repository: git log of /examples/project, skipping 0, at most 3
read       changes of commit: git changes of commits of /examples/project
aggregate  count(changes)
```

## Not supported

- Reading only. Nothing writes to a repository.
- Submodules are not entered.
- A shallow clone shows only the history it has.
