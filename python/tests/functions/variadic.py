"""A function catalog with scalar functions that take a variadic parameter,
which no function of the default catalog does: `describe` takes any number
of int arguments, each passed by name, and `describe_after` one passed by
position before them. `mix` has a signature with a variadic parameter and
one without; `takes` is `describe` for null elements too; `fail` always fails,
so a call without arguments is a zero-argument kernel that raises. The
others give the text of the arguments as their implementation got
them, in order: `describe(a: 1, b: 2)` is `a=1,b=2`."""

from nql.errors import ExecutionError
from nql.functions import default_catalog
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import ScalarFunction
from nql.functions.signatures import Parameter, PassedBy, Signature
from nql.types.default_catalog import INT, TEXT
from nql.types.element import PrimitiveType
from nql.values import Value
from tests.functions.signature_lookup import positional


def fields_parameter() -> Parameter[PrimitiveType]:
    """The variadic parameter of `describe`: the ints it takes, by name."""
    return Parameter("fields", INT, PassedBy.NAME, None, None, variadic=True)


def _describe(**fields: Value) -> Value:
    return ",".join(f"{name}={value}" for name, value in fields.items())


def _describe_after(head: Value, **fields: Value) -> Value:
    return f"{head}:{_describe(**fields)}"


def _takes(**fields: Value) -> Value:
    return ",".join(f"{name}={value}" for name, value in fields.items()) + "!"


def _fail(**fields: Value) -> Value:
    raise ExecutionError("failed")


def _mix(head: Value, tail: Value = None, **fields: Value) -> Value:
    return f"{head}/{tail}/{_describe(**fields)}"


DESCRIBE = ScalarFunction(
    "describe",
    (Signature((fields_parameter(),), TEXT, _describe),),
    takes_null_and_error_elements=False,
)

DESCRIBE_AFTER = ScalarFunction(
    "describe_after",
    (Signature((*positional(head=INT), fields_parameter()), TEXT, _describe_after),),
    takes_null_and_error_elements=False,
)

MIX = ScalarFunction(
    "mix",
    (
        Signature(positional(head=INT), TEXT, _mix),
        Signature((*positional(head=INT, tail=INT), fields_parameter()), TEXT, _mix),
    ),
    takes_null_and_error_elements=False,
)

TAKES = ScalarFunction(
    "takes",
    (Signature((fields_parameter(),), TEXT, _takes),),
    takes_null_and_error_elements=True,
)

FAIL = ScalarFunction(
    "fail",
    (Signature((fields_parameter(),), TEXT, _fail),),
    takes_null_and_error_elements=False,
)

VARIADIC_FUNCTIONS = FunctionCatalog(
    {
        **default_catalog.SCALAR_FUNCTIONS,
        **default_catalog.LIST_FUNCTIONS,
        "describe": DESCRIBE,
        "describe_after": DESCRIBE_AFTER,
        "mix": MIX,
        "takes": TAKES,
        "fail": FAIL,
    }
)
