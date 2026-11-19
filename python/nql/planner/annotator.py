from dataclasses import dataclass
from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.functions.catalog import FunctionCatalog, builtin_functions
from nql.functions.declarations import (
    AggregateFunction,
    BinaryOp,
    Default,
    FlattenFunction,
    GroupFunction,
    ListFunction,
    UnaryOp,
)
from nql.planner import ast
from nql.planner.scope import (
    BodyFrame,
    BoundResolution,
    InputFrame,
    InputResolution,
    PipeFrame,
    Resolution,
    SchemaFrame,
    SchemaResolution,
    Scope,
    SiblingResolution,
    context_cardinality,
    innermost_bound_name,
    resolve,
)
from nql.span import Span
from nql.types import (
    Alignment,
    BoolType,
    Cardinality,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    effective_field_type,
    relative_field_type,
)

# InputResolutions for the names a `*` expands to, in input field order
# (skipping fields the projection has already emitted). Each carries the
# field's effective type so the LQP builder can lower without re-doing
# cardinality work.
type StarExpansion = tuple[InputResolution, ...]


@dataclass(frozen=True)
class CallResolution:
    """What a call resolved to: its function, and its argument per parameter
    name, with a synthesized argument for a parameter the call leaves out
    (`by: {*}`), so the builder builds what was annotated."""

    function: ListFunction
    arguments: dict[str, ast.Expression]


class Annotator:
    """Walks an AST, resolving names and inferring types. Resolutions are
    tagged: a sibling reference points at the producing AST node directly,
    while an input-frame reference records the input expression plus the
    field name so the LQP builder can wrap it in a FieldAccessNode."""

    def __init__(self, catalog: SchemaCatalog, functions: FunctionCatalog | None = None) -> None:
        self._catalog = catalog
        self._functions = functions if functions is not None else builtin_functions()

        # Inferred output type per AST node. Inside a context `K`, every
        # type's cardinality starts with `K` (docs/scope.md).
        self.types: dict[int, NqlType] = {}
        # For each name reference or literal that is lifted to its context,
        # the lift's zip depth: the length of the context the value is paired
        # with (that of the frame the name resolved in; 0 for a literal).
        # The LQP builder lifts the node's own LQP over the innermost input
        # with this zip depth.
        self.zip_depths: dict[int, int] = {}
        # For each NameRef, the tagged Resolution. ast.FieldAccess (`.foo`)
        # has no entry — the LQP builder lowers it to a FieldAccessNode
        # unconditionally.
        self.resolutions: dict[int, Resolution] = {}
        # For each projection `*`, the names it expands to, in input field
        # order. The LQP builder wraps each in a FieldAccessNode against
        # the projection's input.
        self.star_expansions: dict[int, StarExpansion] = {}
        # For each operator, the operator it resolved to in the
        # FunctionCatalog; for each call, its CallResolution. The LQP builder
        # reads them instead of looking them up again.
        self.function_resolutions: dict[int, BinaryOp | UnaryOp | CallResolution] = {}

    def type_of(self, node: ast.Node) -> NqlType:
        return self.types[id(node)]

    def zip_depth_of(self, node: ast.Node) -> int | None:
        return self.zip_depths.get(id(node))

    def resolution_of(self, node: ast.Node) -> Resolution:
        return self.resolutions[id(node)]

    def star_expansion_of(self, node: ast.Star) -> StarExpansion:
        return self.star_expansions[id(node)]

    def binary_operator_of(self, node: ast.BinaryExpr) -> BinaryOp:
        resolved = self.function_resolutions[id(node)]
        assert isinstance(resolved, BinaryOp)
        return resolved

    def unary_operator_of(self, node: ast.UnaryExpr) -> UnaryOp:
        resolved = self.function_resolutions[id(node)]
        assert isinstance(resolved, UnaryOp)
        return resolved

    def call_resolution_of(self, node: ast.Call) -> CallResolution:
        resolved = self.function_resolutions[id(node)]
        assert isinstance(resolved, CallResolution)
        return resolved

    def annotate(self, node: ast.Expression) -> NqlType:
        return self.visit(node, [SchemaFrame(self._catalog)])

    def visit(self, node: ast.Expression, scope: Scope) -> NqlType:
        """The type of `node`. Inside a context `K` its cardinality starts
        with `K`: the node is evaluated once per row of `K` (docs/scope.md)."""
        match node:
            case ast.Literal():
                result = self._visit_literal(node, scope)
            case ast.StructLiteral():
                result = self._visit_struct_literal(node, scope)
            case ast.FieldAccess():
                result = self._visit_field_access(node, scope)
            case ast.BinaryExpr():
                result = self._visit_binary_expr(node, scope)
            case ast.UnaryExpr():
                result = self._visit_unary_expr(node, scope)
            case ast.Bracket():
                result = self._visit_filter(node, scope)
            case ast.Call():
                result = self._visit_call(node, scope)
            case ast.NameRef():
                result = self._visit_name_ref(node, scope)
            case ast.Projection():
                result = self._visit_projection(node, scope)
            case ast.Pipe():
                result = self._visit_pipe(node, scope)
            case ast.ValueProjection():
                result = self._visit_value_projection(node, scope)
            case _:
                assert_never(node)
        self.types[id(node)] = result
        return result

    def _visit_literal(self, node: ast.Literal, scope: Scope) -> NqlType:
        """A literal is one value, lifted to the context `K` with zip depth 0:
        the same value in every row."""
        match node.value:
            case bool():
                element_type = BoolType()
            case int():
                element_type = IntType()
            case float():
                element_type = FloatType()
            case str():
                element_type = TextType()
            case _ as unreachable:
                raise AnnotationError(f"unexpected literal type: {type(unreachable)}", node.span)
        return self._lift_to_context(node, NqlType(element_type), 0, context_cardinality(scope))

    def _visit_field_access(self, node: ast.FieldAccess, scope: Scope) -> NqlType:
        obj_type = self.visit(node.obj, scope)
        if not isinstance(obj_type.element, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        obj_struct = obj_type.element
        if not obj_struct.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        return effective_field_type(
            obj_struct.get_field(node.name).field_type, obj_type.cardinality
        )

    def _visit_binary_expr(self, node: ast.BinaryExpr, scope: Scope) -> NqlType:
        """Both operands start with the context `K`. At least one must be at
        exactly `K`, one value per row; it is lifted to the other. Two
        operands that are both lists in each row are a type error: which of
        their elements pair is not decided by their cardinalities."""
        left_type = self.visit(node.left, scope)
        right_type = self.visit(node.right, scope)
        operator = self._functions.binary_operator(node.op)
        self.function_resolutions[id(node)] = operator
        element_type = operator.resolve(left_type.element, right_type.element)
        if element_type is None:
            raise AnnotationError(f"operator '{node.op}' not supported for these types", node.span)
        context = context_cardinality(scope)
        assert left_type.cardinality[: len(context)] == context
        assert right_type.cardinality[: len(context)] == context
        left_is_list = len(left_type.cardinality) > len(context)
        right_is_list = len(right_type.cardinality) > len(context)
        if left_is_list and right_is_list:
            raise AnnotationError(
                f"operator '{node.op}' cannot be applied between two lists;"
                " write it inside a value projection, e.g. items.(count * price)",
                node.span,
            )
        cardinality = left_type.cardinality if left_is_list else right_type.cardinality
        return NqlType(element_type, cardinality)

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope) -> NqlType:
        operand_type = self.visit(node.operand, scope)
        operator = self._functions.unary_operator(node.op)
        self.function_resolutions[id(node)] = operator
        element_type = operator.resolve(operand_type.element)
        if element_type is None:
            raise AnnotationError(f"unary '{node.op}' not supported for this type", node.span)
        return NqlType(element_type, operand_type.cardinality)

    def _visit_struct_literal(self, node: ast.StructLiteral, scope: Scope) -> NqlType:
        """
        A struct literal is one struct per row of its context K (`()` outside
        any). Its fields are visited in the same context, so their types start
        with K, and are stored relative to K by dropping its axes:

        - field `name: text @ K` stores as `text @ ()`
        - nested field `orders: {...} @ (K, B)` stores as `{...} @ (B,)`
        """
        context = context_cardinality(scope)

        frame = BodyFrame()
        inner_scope: Scope = [*scope, frame]
        out_fields: list[FieldDef] = []
        seen: set[str] = set()
        for item in node.fields:
            if isinstance(item, ast.Star):
                raise AnnotationError(
                    "'*' needs an input to expand; it is allowed only in a projection"
                    " or a 'by:' key list",
                    item.span,
                )
            if item.name in seen:
                raise AnnotationError(f"duplicate field {item.name!r}", item.span)
            seen.add(item.name)
            item_type = self.visit(item.expr, inner_scope)
            frame.entries.append((item.name, SiblingResolution(item.expr)))
            relative_type = relative_field_type(item_type, context)
            out_fields.append(FieldDef(name=item.name, field_type=relative_type))
        return NqlType(StructType(fields=tuple(out_fields)), cardinality=context)

    def _visit_name_ref(self, node: ast.NameRef, scope: Scope) -> NqlType:
        """A name is paired with the rows of the context of the frame it
        resolves in, and broadcast over the rest of the current context `K`
        (docs/scope.md). Its value, stored at cardinality `c` in a frame whose
        context has length `d`, is at `K` followed by `c[d:]` here; when `d`
        is shorter than `K` it is lifted with zip depth `d`."""
        resolved = resolve(scope, node.name)
        if resolved is None:
            match node.name:
                case ast.IT:
                    # `resolve` finds `it` only in the innermost input or pipe
                    # frame, and only when that frame binds `it`. If such a
                    # frame encloses the name, its binder has another name:
                    # point the user at that name.
                    bound_name = innermost_bound_name(scope)
                    if bound_name is not None:
                        raise AnnotationError(
                            f"'it' is not bound here: the binder names this value"
                            f" {bound_name!r}; write {bound_name!r}",
                            node.span,
                        )
                case _:
                    pass
            raise AnnotationError(f"name {node.name!r} not in scope", node.span)
        resolution, resolution_context = resolved
        self.resolutions[id(node)] = resolution
        match resolution:
            case SiblingResolution(producer=producer):
                stored_type = self.types[id(producer)]
            case InputResolution(field_type=field_type):
                stored_type = field_type
            case SchemaResolution(nql_type=nql_type):
                stored_type = nql_type
            case BoundResolution(input_expr=input_expr):
                stored_type = self.types[id(input_expr)]
        context = context_cardinality(scope)
        zip_depth = len(resolution_context)
        assert zip_depth <= len(context) and zip_depth <= len(stored_type.cardinality)
        return self._lift_to_context(node, stored_type, zip_depth, context)

    def _lift_to_context(
        self, node: ast.Expression, stored_type: NqlType, zip_depth: int, context: Cardinality
    ) -> NqlType:
        """The type of a name or literal whose value has `stored_type`, read
        in `context`: zipped with the first `zip_depth` axes of `context` and
        broadcast over the rest. When `zip_depth` is shorter than `context`,
        records it so the LQP builder lifts the node (`_lift_to_context`
        there); otherwise the value is already at `context`.

        When `0 < zip_depth` and the value has an axis at `zip_depth`, that
        axis holds one list per row of axis `zip_depth - 1`, not per row of
        the last axis of `context` it now follows: the lifted type mints a
        fresh alignment for it (see lqp.LiftNode)."""
        if zip_depth == len(context):
            return stored_type
        self.zip_depths[id(node)] = zip_depth
        stored_cardinality = stored_type.cardinality
        if 0 < zip_depth < len(stored_cardinality):
            regrouped_axis = Alignment()
            lifted_cardinality = (
                *context,
                regrouped_axis,
                *stored_cardinality[zip_depth + 1 :],
            )
        else:
            lifted_cardinality = context + stored_cardinality[zip_depth:]
        return NqlType(stored_type.element, lifted_cardinality)

    def _visit_call(self, node: ast.Call, scope: Scope) -> NqlType:
        """
        A call resolves its name before its arguments, so the first unknown
        function in source order is reported. The functions today are the
        aggregates, which take one positional argument, `group` (see
        `_visit_group`) and `flatten` (see `_visit_flatten`). The arguments
        are checked against the function's parameters (`_bind_arguments`)
        before any is visited.
        """
        # Resolve the function.
        function = self._functions.function(node.name)
        if function is None:
            raise AnnotationError(f"unknown function {node.name!r}", node.span)
        arguments = self._bind_arguments(node, function)
        self.function_resolutions[id(node)] = CallResolution(function, arguments)

        match function:
            case AggregateFunction():
                return self._visit_aggregate(node, function, arguments, scope)
            case GroupFunction():
                return self._visit_group(node, arguments, scope)
            case FlattenFunction():
                return self._visit_flatten(node, arguments, scope)
            case _:
                raise AssertionError(f"no annotation for function {function.name!r}")

    def _visit_aggregate(
        self,
        node: ast.Call,
        function: AggregateFunction,
        arguments: dict[str, ast.Expression],
        scope: Scope,
    ) -> NqlType:
        """
        An aggregate's result is at its context K: the cardinality of the
        innermost enclosing projection, value projection, filter predicate or
        `group` `by:` body (`()` at top level). Its operand starts with K, and
        it folds every axis of the operand past K; there must be at least one.

        - top level, `sum(courses.lectures.week)`: `(C, L)` → `()`
        - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
        - `courses.{n: count(students)}`: K = `(C,)`, `(C, S)` → `(C,)`
        - error: `sum(sum(courses.lectures.week))`, the inner sum is already `()`
        """
        # Fold the operand's axes past the enclosing context.
        operand_type = self.visit(arguments["operand"], scope)
        cardinality = context_cardinality(scope)
        if len(operand_type.cardinality) <= len(cardinality):
            raise AnnotationError(
                f"aggregate '{function.name}' operand has nothing to fold"
                " beneath the enclosing context",
                node.span,
            )

        # Type one element through the function.
        element_type = function.resolve(operand_type.element)
        if element_type is None:
            raise AnnotationError(
                f"aggregate '{function.name}' not supported for this type",
                node.span,
            )
        return NqlType(element_type, cardinality)

    def _bind_arguments(self, node: ast.Call, function: ListFunction) -> dict[str, ast.Expression]:
        """The call's argument for each of `function`'s parameters: positional
        arguments in order, named ones by name, and a synthesized argument for
        a named parameter the call leaves out. Checks, in this order, for a
        duplicate named argument, a named argument the function does not
        have, and the number of positional arguments."""
        # Check for duplicate named arguments.
        seen: set[str] = set()
        for named_arg in node.named_args:
            if named_arg.name in seen:
                raise AnnotationError(f"duplicate argument {named_arg.name!r}", named_arg.span)
            seen.add(named_arg.name)

        # Check that each named argument names a named parameter.
        named_parameter_names = {parameter.name for parameter in function.named_parameters}
        for named_arg in node.named_args:
            if named_arg.name not in named_parameter_names:
                raise AnnotationError(
                    f"function {node.name!r} has no parameter {named_arg.name!r}", named_arg.span
                )

        # Check the number of positional arguments; the text says "positional"
        # only where the function also takes named arguments.
        if len(node.args) != len(function.positional_parameters):
            kind = "positional argument" if function.named_parameters else "argument"
            plural = "" if len(function.positional_parameters) == 1 else "s"
            raise AnnotationError(
                f"function {node.name!r} takes {len(function.positional_parameters)}"
                f" {kind}{plural}, got {len(node.args)}",
                node.span,
            )

        # Bind the positional arguments in order and the named ones by name,
        # synthesizing the default of a named parameter the call leaves out.
        arguments = dict(zip(function.positional_parameters, node.args, strict=True))
        given = {named_arg.name: named_arg.expr for named_arg in node.named_args}
        for parameter in function.named_parameters:
            if parameter.name in given:
                arguments[parameter.name] = given[parameter.name]
            else:
                arguments[parameter.name] = self._default_argument(parameter.default, node.span)
        return arguments

    @staticmethod
    def _default_argument(default: Default, span: Span) -> ast.Expression:
        """The argument a call that leaves out a parameter gets, at the call's span."""
        match default:
            case Default.ALL_FIELDS:
                return ast.StructLiteral(span=span, fields=[ast.Star(span=span)])

    def _visit_filter(self, node: ast.Bracket, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(context_cardinality(scope)):
            raise AnnotationError(self._singleton_message("filter", scope), node.obj.span)

        predicate_scope = self._element_scope(node.obj, input_type, scope, node.binder)
        predicate_type = self.visit(node.expr, predicate_scope)
        # The predicate starts with the input's cardinality; it must be one
        # bool per element, not a list per element.
        if len(predicate_type.cardinality) != len(input_cardinality):
            raise AnnotationError("filter predicate has incompatible cardinality", node.expr.span)
        if not isinstance(predicate_type.element, BoolType):
            raise AnnotationError("filter predicate must be bool", node.expr.span)
        # Output cardinality contract is documented on lqp.FilterNode.
        return NqlType(input_type.element, (*input_cardinality[:-1], Alignment()))

    def _visit_group(
        self, node: ast.Call, arguments: dict[str, ast.Expression], scope: Scope
    ) -> NqlType:
        """`group(x, by: {k1, k2})`. The `by:` struct literal is the key: it
        is evaluated per element of `x` like the body of `x.{...}`, and
        elements with equal keys form a group. Each output row is the key's
        fields spliced next to `value`. Without `by:` the key is the whole
        element, as with `by: {*}`: `group` finds distinct elements and
        `value` holds each one's occurrences.

        `group` takes its input as it is at the enclosing context K: every
        axis of `x` past K is concatenated into one list of elements, which
        the groups partition, once per row of K. At top level
        `group(courses.lectures, by: {week})` groups all lectures by week, not
        each course's; inside `courses.{...}`, `group(lectures, by: {week})`
        groups each course's.

        `value` rows are the elements without the fields the key carries:
        an element field is dropped when `by:` has a field of that name
        (docs/query-language.md, Group)."""
        by = arguments["by"]
        input_expr = arguments["input"]

        input_type = self.visit(input_expr, scope)
        if not isinstance(input_type.element, StructType):
            raise AnnotationError("group requires a struct", node.span)
        input_struct = input_type.element
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(context_cardinality(scope)):
            raise AnnotationError(self._singleton_message("group", scope), node.span)
        if not isinstance(by, ast.StructLiteral):
            raise AnnotationError("'by:' must be a struct literal, e.g. by: {status}", by.span)

        # Evaluate the key per element.
        key_struct, key_spans = self._visit_projection_body(
            by.fields, input_expr, input_type, scope
        )
        # `by` is not visited as a struct literal; it is typed as a body over
        # the element, the type the builder's key projection has.
        self.types[id(by)] = NqlType(key_struct, input_cardinality)

        # A key cannot be named `value`, whether written out or expanded by `*`.
        if key_struct.has_field("value"):
            raise AnnotationError(
                "group key 'value' conflicts with group value field", key_spans["value"]
            )

        # A key named like an element field must be that field, because the
        # field is dropped from `value` rows. This is not a limit of the
        # language: such a key could be computed fine. It guards against a
        # key that silently replaces the element field the user meant to keep.
        def renames_element_field(item: ast.BodyItem) -> bool:
            match item:
                case ast.StructItem(name=name, expr=ast.NameRef(name=read)):
                    return input_struct.has_field(name) and read != name
                case ast.StructItem(name=name):
                    return input_struct.has_field(name)
                case ast.Star():
                    return False

        if renamed := next((item for item in by.fields if renames_element_field(item)), None):
            assert isinstance(renamed, ast.StructItem)
            raise AnnotationError(
                f"group key {renamed.name!r} is not a pure field reference; give the key"
                " another name, e.g. {k: ...}",
                renamed.span,
            )

        # Splice the key next to `value`, which drops the fields the key carries.
        key_names = {key_field.name for key_field in key_struct.fields}
        value_type = NqlType(
            StructType(fields=tuple(f for f in input_struct.fields if f.name not in key_names)),
            cardinality=(Alignment(),),
        )
        # Every axis of the input past the context is concatenated into one
        # list of rows, which the groups partition.
        output_cardinality = (*context_cardinality(scope), Alignment())
        return NqlType(
            StructType(fields=(*key_struct.fields, FieldDef(name="value", field_type=value_type))),
            cardinality=output_cardinality,
        )

    def _visit_flatten(
        self, node: ast.Call, arguments: dict[str, ast.Expression], scope: Scope
    ) -> NqlType:
        """`flatten(x)` concatenates every axis of `x` past the enclosing
        context K into one list, with a fresh alignment, once per row of K.
        `x` needs at least two axes past K: with one it is already a list per
        row of K, and there is nothing to flatten.

        - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` → `(F,)`
        - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` → `(D, F)`
        - error: `flatten(students)`, one axis past K
        """
        input_type = self.visit(arguments["input"], scope)
        context = context_cardinality(scope)
        if len(input_type.cardinality) - len(context) < 2:
            raise AnnotationError(
                "flatten input has nothing to flatten beneath the enclosing context;"
                " it needs a nested list",
                node.span,
            )
        return NqlType(input_type.element, (*context, Alignment()))

    def _visit_pipe(self, node: ast.Pipe, scope: Scope) -> NqlType:
        """`x | e` (docs/scope.md). Both sides are visited in the pipe's own
        context, so `x | it` types as `x`."""
        self.visit(node.input, scope)
        pipe_frame = PipeFrame(node.input, bound_name=self._bound_name(node.binder))
        return self.visit(node.body, [*scope, pipe_frame])

    @staticmethod
    def _singleton_message(construct: str, scope: Scope) -> str:
        """A filter or `group` needs an input longer than the enclosing
        context; inside a row, a value at exactly the context is one value
        per row."""
        message = f"{construct} requires a non-singleton input"
        if context_cardinality(scope):
            message += "; this is a single value per enclosing row"
        return message

    def _visit_projection(self, node: ast.Projection, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        result_struct, _ = self._visit_projection_body(
            node.items, node.obj, input_type, scope, node.binder
        )
        return NqlType(result_struct, input_type.cardinality)

    def _visit_value_projection(self, node: ast.ValueProjection, scope: Scope) -> NqlType:
        """`input.(expr)`, typed like one projection item (docs/scope.md):
        `expr` is visited per element of the input, so its type starts with
        the input's cardinality."""
        input_type = self.visit(node.obj, scope)
        element_scope = self._element_scope(node.obj, input_type, scope, node.binder)
        return self.visit(node.expr, element_scope)

    @classmethod
    def _element_scope(
        cls,
        input_expr: ast.Expression,
        input_type: NqlType,
        scope: Scope,
        binder: ast.Binder | None = None,
    ) -> Scope:
        """The scope of a body evaluated once per element of `input_expr`: a
        projection or value projection body, a filter predicate or `group`'s
        `by:`. It is `scope` plus an input frame for the element, which binds
        the binder's name (`it` without one) and resolves the element's
        fields (docs/scope.md)."""
        bound_name = cls._bound_name(binder)
        return [
            *scope,
            InputFrame(input_expr=input_expr, input_type=input_type, bound_name=bound_name),
        ]

    @staticmethod
    def _bound_name(binder: ast.Binder | None) -> str:
        """The name a frame binds: the binder's, or `it` without one."""
        return ast.IT if binder is None else binder.name

    def _visit_projection_body(
        self,
        items: list[ast.BodyItem],
        input_expr: ast.Expression,
        input_type: NqlType,
        scope: Scope,
        binder: ast.Binder | None = None,
    ) -> tuple[StructType, dict[str, Span]]:
        """The body of `input.{items}`, evaluated per element of the input:
        an input frame for the element plus a growing output frame. Also
        the `by:` body of `group`. Returns the body's element type and, per
        output field, the span of the item that produced it."""
        element_scope = self._element_scope(input_expr, input_type, scope, binder)
        input_frame = element_scope[-1]
        assert isinstance(input_frame, InputFrame)

        output_frame = BodyFrame()
        item_scope: Scope = [*element_scope, output_frame]
        out_fields: list[FieldDef] = []
        seen: set[str] = set()
        spans: dict[str, Span] = {}

        for item in items:
            match item:
                case ast.Star():
                    if not isinstance(input_type.element, StructType):
                        raise AnnotationError("'*' needs a struct input to expand", item.span)
                    input_struct = input_type.element
                    expansion: list[InputResolution] = []
                    for field_def in input_struct.fields:
                        if field_def.name in seen:
                            continue
                        resolution = input_frame.field_resolution(field_def.name)
                        assert resolution is not None
                        expansion.append(resolution)
                        out_fields.append(field_def)
                        seen.add(field_def.name)
                        spans[field_def.name] = item.span
                        output_frame.entries.append((field_def.name, resolution))
                    self.star_expansions[id(item)] = tuple(expansion)
                case ast.StructItem(name=name, expr=expr):
                    if name in seen:
                        raise AnnotationError(f"duplicate output field {name!r}", item.span)
                    expr_type = self.visit(expr, item_scope)
                    relative_type = relative_field_type(expr_type, input_type.cardinality)
                    out_fields.append(FieldDef(name=name, field_type=relative_type))
                    seen.add(name)
                    spans[name] = item.span
                    output_frame.entries.append((name, SiblingResolution(expr)))

        return StructType(fields=tuple(out_fields)), spans
