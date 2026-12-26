---
title: The file system
summary: Query a directory, with the files' sizes, text and lines.
order: 36
section: Sources
---

# The file system

`fs:DIR` is a directory as data. `.git` is left out here by the step of `recurse`:

```console
$ cp -r project/tinylink demo
$ printf '# TODO: expire old links\n' >> demo/store.py
$ nq 'recurse(it, f => f.entries[name != ".git"])[kind = "file"].path' fs:demo
["limits.py", "metrics.py", "server.py", "shorten.py", "store.py"]
```

## What is in it

```console
$ nq schema fs:demo
it, demo
  name         text
  path         text
  size         int
  modified     timestamp
  kind         kind
  extension    text?
  entries    → list(file)
  parent     → file?
  text       → text?
  lines      → list({number: int, text: text})

file
  name         text
  path         text
  size         int
  modified     timestamp
  kind         kind
  extension    text?
  entries    → list(file)
  parent     → file?
  text       → text?
  lines      → list({number: int, text: text})
```

The directory you name is the input, so `entries` and `name` are names. Every
file and directory is a record of the same type. `size` is 0 for a directory.
`text` is null for a directory and for a file that is not UTF-8.

## Largest files

```console
$ nq 'sort(recurse(it, f => f.entries[name != ".git"])[kind = "file"], by: desc(size))[:3].{path, size}' fs:project -t table
path                size
──────────────────  ────
tinylink/server.py   399
tinylink/store.py    280
tinylink/limits.py   216
```

## Lines per extension

```console
$ nq 'group(recurse(it, f => f.entries[name != ".git"])[kind = "file"].{ext: extension ?? "", n: count(lines)}, by: {ext}, into: {files: count(it), lines: sum(n)})' fs:project -t table
ext  files  lines
───  ─────  ─────
md       1      5
py       7     74
```

## TODOs

```console
$ nq 'recurse(it, f => f.entries)[kind = "file"].{path, todo: lines[contains(text, "TODO")].{number, text}} | it[count(todo) > 0]' fs:demo
[{"path": "store.py", "todo": [{"number": 19, "text": "# TODO: expire old links"}]}]
```

## Patterns

`glob(path, pattern)` matches `*`, `**` and `?`. A pattern without a `/` is
matched against the name alone.

```console
$ nq 'recurse(it, f => f.entries)[glob(path, "tests/*.py")].path' fs:project
["tests/test_metrics.py", "tests/test_shorten.py"]
```

## What is pushed down

The fields used, so a query that needs no `size`, `modified` or `kind` does not
look at each file, and a slice such as `entries[:10]`. Filters and sorts are done
by NQL.

```console
$ nq explain 'entries[:2].name' fs:project
read  entries of file: /examples/project, at most 2 each, names only
```

## Not supported

Reading only. Symbolic links are not followed. A directory without permission
ends the query.

The tutorial [Write a package](../tutorials/write-a-package.md) builds this
source, step by step.
