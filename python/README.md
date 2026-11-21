# NQL — Python implementation

## Setup

Requires Python 3.12+ and [uv](https://docs.astral.sh/uv/).

```sh
cd python
uv sync --extra dev
```

## Test

```sh
uv run pytest
uv run pytest -v                  # verbose
uv run pytest tests/test_parser.py  # single file
```

## Lint & format

```sh
uv run ruff check .
uv run ruff format .
```

## Type check

```sh
uv run pyright
```

## Compare two revisions

`tools/querydiff.py` runs the test corpus and thousands of generated queries
on a base revision and on this checkout, and reports every query whose type,
plan, hover, error or value differs:

```sh
uv run python tools/querydiff.py compare origin/main
```
