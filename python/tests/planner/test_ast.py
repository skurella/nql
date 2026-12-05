import pytest

from nql.planner import ast
from nql.planner.parser import Parser


def _first_step_text(query: str) -> str:
    """The first step of the body of `query`'s outermost dot, written as
    the step's own text."""
    dot = Parser().parse(query)
    assert isinstance(dot, ast.Dot)
    match ast.first_step(dot.body):
        case ast.FieldAccess(name=name):
            return f".{name}"
        case ast.StructProjection(struct=ast.Struct(fields=fields)):
            names = ", ".join(field.name for field in fields if isinstance(field, ast.NamedField))
            return f".{{{names}}}"
        case ast.ValueProjection(expr=ast.NameRef(name=name)):
            return f".({name})"
        case step:
            raise AssertionError(f"unexpected step {step!r}")


@pytest.mark.parametrize(
    ("query", "step"),
    [
        # The body is the step itself.
        ("x.a", ".a"),
        ("x.{c}", ".{c}"),
        ("x.(e)", ".(e)"),
        # Later dots apply to what the first step gives.
        ("x.a.b", ".a"),
        ("x.a.b.c", ".a"),
        ("x.{c}.b", ".{c}"),
        ("x.(e).b", ".(e)"),
        # So do brackets, however many.
        ("x.a[p]", ".a"),
        ("x.a[p][q]", ".a"),
        ("x.a[p].b", ".a"),
        ("x.{c}[p]", ".{c}"),
        ("x.(e)[p][q]", ".(e)"),
        ("x.a.b[p].c", ".a"),
        # A bracket on the dot's source, or parentheses around it, belong to
        # the source: the body is what follows the last dot outside them.
        ("x[p].a", ".a"),
        ("x[p].a.b", ".a"),
        ("(x.a).b", ".b"),
        ("(x.a).{c}.b", ".{c}"),
        # `!` takes everything before it, so it ends the source too.
        ("x.a!.b", ".b"),
    ],
)
def test_first_step(query: str, step: str) -> None:
    assert _first_step_text(query) == step


def test_first_step_of_a_body_without_one() -> None:
    """Only a dot's body starts with a step; anything else is a builder bug."""
    with pytest.raises(AssertionError, match="starts with a step"):
        ast.first_step(Parser().parse("x"))
