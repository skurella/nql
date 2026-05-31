"""Serializing executor results to JSON.

The executor produces in-memory `Value`s that are JSON-native except for type
values, which stay structured as `TypeValue` shapes (so type operations can
remain structural). Rendering a type value to its canonical NQL string is a
presentation concern handled here, at the serialization boundary — not in the
executor and not baked into the LQP. This is the single Value -> JSON path;
both the test harness and the web bridge route through it.
"""

from nql.type_syntax import is_type_value, render_type


def value_json_default(obj: object) -> str:
    """`json.dumps(default=...)` hook: render a type value to its canonical NQL
    string. It fires only on the leaves `json` cannot serialize itself — the
    `TypeValue` shapes — so structs and arrays recurse through `json`
    natively."""
    if is_type_value(obj):
        return render_type(obj)
    raise TypeError(f"cannot serialize {type(obj).__name__} to JSON")
