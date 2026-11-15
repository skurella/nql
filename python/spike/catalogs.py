"""Catalogs with the test catalog's types and reshaped data: tables of 0-7
rows and nested lists of varying, often different, lengths, some ints
replaced by 0 (adapted from the reviewer's mutation script). The test
catalog alone has 3 rows per table and equal-length nested lists, which
would hide a rewrite that reads the wrong donor."""

import copy
import random

from nql.catalog import SchemaCatalog


def _mutate(v, r):
    if isinstance(v, list):
        if not v:
            return []
        n = r.choice([0, 1, 2, 3, 4, 5, 7])
        return [_mutate(copy.deepcopy(r.choice(v)), r) for _ in range(n)]
    if isinstance(v, dict):
        return {k: _mutate(x, r) for k, x in v.items()}
    if isinstance(v, bool):
        return v if r.random() < 0.8 else not v
    if isinstance(v, int) and r.random() < 0.3:
        return r.choice([0, 1, 2, 3, 90, 2024, -7, 10**30])
    if isinstance(v, float) and r.random() < 0.3:
        return r.choice([0.0, -1.5, 1e300, v * 3])
    if isinstance(v, str) and r.random() < 0.2:
        return r.choice(["Ada", "Mead", "", "VLSI Design", v + "x"])
    return v


def variant(base: SchemaCatalog, seed: int) -> SchemaCatalog:
    r = random.Random(seed)
    c = SchemaCatalog()
    for n in base.names():
        c.register(n, base.get_type(n), _mutate(base.get_value(n), r))
    return c
