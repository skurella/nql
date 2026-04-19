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
