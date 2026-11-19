from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.functions.catalog import FunctionCatalog, builtin_functions
from nql.functions.declarations import (
    AggregateFunction,
    Default,
    FlattenFunction,
    GroupFunction,
    ListFunction,
)
from nql.planner import ast, lqp
from nql.planner.scope import (
    BodyFrame,
    InputFrame,
    PipeFrame,
    SchemaFrame,
    Scope,
    context_cardinality,
    context_input,
    innermost_bound_name,
    resolve,
)
from nql.span import Span
from nql.types import (
    Alignment,
    BoolType,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    effective_field_type,
    relative_field_type,
    struct_element,
)


class Builder:
    """Builds the LQP of a query in one walk over its AST, resolving names
    and checking types as it goes; a query that does not type-check raises
    `AnnotationError`. Each visit returns the node's LQP, and the node's type
    is that LQP's `output_type`: inside a context `K`, its cardinality starts
    with `K` (docs/scope.md).

    Per docs/lqp.md, the LQP is a single-tier DAG:

    - Sibling references inside a struct/projection body lower to direct
      edges into the bound node's already-built LQP.
    - Name references that cross the input frame of a projection, value
      projection or filter lower to a FieldAccessNode wrapping that input's
      LQP, one per frame and field.
    - The dot-access syntax (`.foo`) always lowers to a FieldAccessNode.
    - A name reference or literal whose value is at a shorter context than
      its own is wrapped in a LiftNode over the innermost input; a binary
      operator lifts an operand that is one value per row to the other
      operand. No other node lifts.

    Each visit checks what the query could get wrong about a node before it
    builds that node, so an LQP node's own invariants (`__post_init__`) never
    report a user's error. (`group` builds its key before checking the key's
    names: the key's errors come first, and its node does not depend on
    them.)

    No optimization passes run here; this is the literal AST-built form
    described in the design doc. Static-shortcut and CSE passes belong
    in later passes (none implemented yet).

    A Builder builds one query once: construct a fresh Builder per query."""

    def __init__(self, catalog: SchemaCatalog, functions: FunctionCatalog | None = None) -> None:
        self._catalog = catalog
        self._functions = functions if functions is not None else builtin_functions()
        # LQP for every AST node visited so far, keyed by `id(node)`, and for
        # a written `by:` its key projection.
        self._built: dict[int, lqp.LQPNode] = {}
        # Source span for each LQP node, keyed by `id(lqp_node)`: the first
        # AST node that produced it, or for nodes the builder adds itself
        # (lifts, group keys, `*` reads) the source they stand for.
        self._spans: dict[int, Span] = {}

    def build(self, node: ast.Expression) -> lqp.LQPNode:
        return self.visit(node, [SchemaFrame(self._catalog)])

    def lqp_of(self, node: ast.Node) -> lqp.LQPNode:
        """The LQP built for an AST node, lifted to its context."""
        return self._built[id(node)]

    def type_of(self, node: ast.Node) -> NqlType:
        """The type of a built AST node: its LQP's output type."""
        return self.lqp_of(node).output_type

    def source_span(self, node: lqp.LQPNode) -> Span | None:
        """The query text an LQP node came from, if this builder built it."""
        return self._spans.get(id(node))

    def visit(self, node: ast.Expression, scope: Scope) -> lqp.LQPNode:
        """The LQP of `node`, evaluated once per row of the context `K`."""
        assert id(node) not in self._built, "AST node built twice"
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
        # First wins: a node shared by a wrapper (`x.(e)` returns e's LQP)
        # keeps the inner span, and a sibling ref keeps its definition's.
        self._spans.setdefault(id(result), self._own_span(node))
        self._built[id(node)] = result
        return result

    @staticmethod
    def _own_span(node: ast.Expression) -> Span:
        """The query text of `node` itself: a bracket or projection is its own
        `[...]` / `.{...}`, not its input."""
        match node:
            case ast.Bracket(suffix_span=span) | ast.Projection(suffix_span=span):
                return span
            case _:
                return node.span

    def _visit_literal(self, node: ast.Literal, scope: Scope) -> lqp.LQPNode:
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
        literal = lqp.LiteralNode(output_type=NqlType(element_type), value=node.value)
        return self._lift_to_context(literal, node, 0, scope)

    def _visit_field_access(self, node: ast.FieldAccess, scope: Scope) -> lqp.LQPNode:
        obj = self.visit(node.obj, scope)
        obj_type = obj.output_type
        if not isinstance(obj_type.element, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        obj_struct = obj_type.element
        if not obj_struct.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        return lqp.FieldAccessNode(
            output_type=effective_field_type(
                obj_struct.get_field(node.name).field_type, obj_type.cardinality
            ),
            producer=obj,
            field_name=node.name,
        )

    def _visit_binary_expr(self, node: ast.BinaryExpr, scope: Scope) -> lqp.LQPNode:
        """Both operands start with the context `K`. At least one must be at
        exactly `K`, one value per row; it is lifted to the other. Two
        operands that are both lists in each row are a type error: which of
        their elements pair is not decided by their cardinalities."""
        left = self.visit(node.left, scope)
        right = self.visit(node.right, scope)
        left_type = left.output_type
        right_type = right.output_type
        operator = self._functions.binary_operator(node.op)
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
        # The shorter operand is one value per row of the context: pair it
        # with those rows.
        lifted_left = self._lift_operand(left, right, node.left.span)
        lifted_right = self._lift_operand(right, lifted_left, node.right.span)
        return lqp.BinaryExprNode(
            output_type=NqlType(element_type, cardinality),
            op=operator,
            left=lifted_left,
            right=lifted_right,
        )

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope) -> lqp.LQPNode:
        operand = self.visit(node.operand, scope)
        operand_type = operand.output_type
        operator = self._functions.unary_operator(node.op)
        element_type = operator.resolve(operand_type.element)
        if element_type is None:
            raise AnnotationError(f"unary '{node.op}' not supported for this type", node.span)
        return lqp.UnaryExprNode(
            output_type=NqlType(element_type, operand_type.cardinality),
            op=operator,
            operand=operand,
        )

    def _visit_struct_literal(self, node: ast.StructLiteral, scope: Scope) -> lqp.LQPNode:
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
            item_lqp = self.visit(item.expr, inner_scope)
            frame.entries.append((item.name, item_lqp))
            relative_type = relative_field_type(item_lqp.output_type, context)
            out_fields.append(FieldDef(name=item.name, field_type=relative_type))
        # One struct per row of the context; every field already starts with it.
        return lqp.ProjectionNode(
            output_type=NqlType(StructType(fields=tuple(out_fields)), cardinality=context),
            fields=tuple(frame.entries),
            input=context_input(scope) if context else None,
        )

    def _visit_name_ref(self, node: ast.NameRef, scope: Scope) -> lqp.LQPNode:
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
        # The value where it is stored, lifted to the current context.
        stored, resolution_context = resolved
        zip_depth = len(resolution_context)
        assert zip_depth <= len(context_cardinality(scope))
        assert zip_depth <= len(stored.output_type.cardinality)
        return self._lift_to_context(stored, node, zip_depth, scope)

    def _lift_to_context(
        self, stored: lqp.LQPNode, node: ast.Expression, zip_depth: int, scope: Scope
    ) -> lqp.LQPNode:
        """`stored`, the value of a name or literal, read in the context of
        `scope`: zipped with the first `zip_depth` axes of the context and
        broadcast over the rest. When `zip_depth` is the whole context, the
        value is already at the context and is returned unchanged."""
        self._spans.setdefault(id(stored), node.span)
        if zip_depth == len(context_cardinality(scope)):
            return stored
        donor = context_input(scope)
        assert donor is not None
        return self._lift(stored, donor, zip_depth, node.span)

    def _lift_operand(self, operand: lqp.LQPNode, other: lqp.LQPNode, span: Span) -> lqp.LQPNode:
        """`operand` lifted to `other` when it is shorter: it is one value per
        row of the context, so it is zipped with all its axes."""
        operand_depth = len(operand.output_type.cardinality)
        if operand_depth >= len(other.output_type.cardinality):
            return operand
        return self._lift(operand, other, operand_depth, span)

    def _lift(
        self, producer: lqp.LQPNode, donor: lqp.LQPNode, zip_depth: int, span: Span
    ) -> lqp.LiftNode:
        """`producer` zipped with the first `zip_depth` axes of `donor` and
        broadcast over the rest; its source is `span`."""
        producer_type = producer.output_type
        output_cardinality = donor.output_type.cardinality + producer_type.cardinality[zip_depth:]
        lift = lqp.LiftNode(
            output_type=NqlType(producer_type.element, output_cardinality),
            producer=producer,
            donor=donor,
            zip_depth=zip_depth,
        )
        self._spans[id(lift)] = span
        return lift

    def _visit_call(self, node: ast.Call, scope: Scope) -> lqp.LQPNode:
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

        match function:
            case AggregateFunction():
                return self._visit_aggregate(node, function, arguments, scope)
            case GroupFunction():
                return self._visit_group(node, arguments, scope)
            case FlattenFunction():
                return self._visit_flatten(node, arguments, scope)
            case _:
                raise AssertionError(f"no LQP for function {function.name!r}")

    def _visit_aggregate(
        self,
        node: ast.Call,
        function: AggregateFunction,
        arguments: dict[str, ast.Expression],
        scope: Scope,
    ) -> lqp.LQPNode:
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
        operand = self.visit(arguments["operand"], scope)
        operand_type = operand.output_type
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
        return lqp.AggregateNode(
            output_type=NqlType(element_type, cardinality),
            function=function,
            operand=operand,
        )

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

    def _visit_filter(self, node: ast.Bracket, scope: Scope) -> lqp.LQPNode:
        input_lqp = self.visit(node.obj, scope)
        input_type = input_lqp.output_type
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(context_cardinality(scope)):
            raise AnnotationError(self._singleton_message("filter", scope), node.obj.span)

        predicate_scope = self._element_scope(input_lqp, scope, node.binder)
        predicate = self.visit(node.expr, predicate_scope)
        predicate_type = predicate.output_type
        # The predicate starts with the input's cardinality; it must be one
        # bool per element, not a list per element.
        if len(predicate_type.cardinality) != len(input_cardinality):
            raise AnnotationError("filter predicate has incompatible cardinality", node.expr.span)
        if not isinstance(predicate_type.element, BoolType):
            raise AnnotationError("filter predicate must be bool", node.expr.span)
        # Output cardinality contract is documented on lqp.FilterNode.
        return lqp.FilterNode(
            output_type=NqlType(input_type.element, (*input_cardinality[:-1], Alignment())),
            input=input_lqp,
            predicate=predicate,
        )

    def _visit_group(
        self, node: ast.Call, arguments: dict[str, ast.Expression], scope: Scope
    ) -> lqp.LQPNode:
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

        input_lqp = self.visit(input_expr, scope)
        input_type = input_lqp.output_type
        if not isinstance(input_type.element, StructType):
            raise AnnotationError("group requires a struct", node.span)
        input_struct = input_type.element
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(context_cardinality(scope)):
            raise AnnotationError(self._singleton_message("group", scope), node.span)
        if not isinstance(by, ast.StructLiteral):
            raise AnnotationError("'by:' must be a struct literal, e.g. by: {status}", by.span)

        # Evaluate the key per element. `by` is not visited as a struct
        # literal; it is built as a body over the element.
        key_lqp, key_spans = self._visit_projection_body(by.fields, input_lqp, scope)
        self._spans.setdefault(id(key_lqp), by.span)
        if any(named_arg.expr is by for named_arg in node.named_args):
            # A written `by:` has a type to show. A left-out one is built from
            # an AST that lives only during this call, so its `id` is not kept.
            self._built[id(by)] = key_lqp
        key_struct = struct_element(key_lqp.output_type)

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
        output_struct = StructType(
            fields=(*key_struct.fields, FieldDef(name="value", field_type=value_type))
        )
        return lqp.GroupByNode(
            output_type=NqlType(output_struct, cardinality=output_cardinality),
            input=input_lqp,
            key=key_lqp,
        )

    def _visit_flatten(
        self, node: ast.Call, arguments: dict[str, ast.Expression], scope: Scope
    ) -> lqp.LQPNode:
        """`flatten(x)` concatenates every axis of `x` past the enclosing
        context K into one list, with a fresh alignment, once per row of K.
        `x` needs at least two axes past K: with one it is already a list per
        row of K, and there is nothing to flatten.

        - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` → `(F,)`
        - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` → `(D, F)`
        - error: `flatten(students)`, one axis past K
        """
        input_lqp = self.visit(arguments["input"], scope)
        input_type = input_lqp.output_type
        context = context_cardinality(scope)
        if len(input_type.cardinality) - len(context) < 2:
            raise AnnotationError(
                "flatten input has nothing to flatten beneath the enclosing context;"
                " it needs a nested list",
                node.span,
            )
        return lqp.FlattenNode(
            output_type=NqlType(input_type.element, (*context, Alignment())),
            input=input_lqp,
        )

    def _visit_pipe(self, node: ast.Pipe, scope: Scope) -> lqp.LQPNode:
        """`x | e` (docs/scope.md). Both sides are visited in the pipe's own
        context, so `x | it` types as `x`. A pipe has no node of its own: the
        bound name (`it` or the binder's) in the body is a direct edge to the
        input's LQP."""
        input_lqp = self.visit(node.input, scope)
        pipe_frame = PipeFrame(input_lqp, bound_name=self._bound_name(node.binder))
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

    def _visit_projection(self, node: ast.Projection, scope: Scope) -> lqp.LQPNode:
        input_lqp = self.visit(node.obj, scope)
        projection, _ = self._visit_projection_body(node.items, input_lqp, scope, node.binder)
        return projection

    def _visit_value_projection(self, node: ast.ValueProjection, scope: Scope) -> lqp.LQPNode:
        """`input.(expr)`, typed like one projection item (docs/scope.md):
        `expr` is visited per element of the input, so its type starts with
        the input's cardinality. There is no node to assemble a struct: the
        value per element is its LQP."""
        input_lqp = self.visit(node.obj, scope)
        element_scope = self._element_scope(input_lqp, scope, node.binder)
        return self.visit(node.expr, element_scope)

    @classmethod
    def _element_scope(
        cls, input_lqp: lqp.LQPNode, scope: Scope, binder: ast.Binder | None = None
    ) -> Scope:
        """The scope of a body evaluated once per element of `input_lqp`: a
        projection or value projection body, a filter predicate or `group`'s
        `by:`. It is `scope` plus an input frame for the element, which binds
        the binder's name (`it` without one) and resolves the element's
        fields (docs/scope.md)."""
        return [*scope, InputFrame(input_lqp, bound_name=cls._bound_name(binder))]

    @staticmethod
    def _bound_name(binder: ast.Binder | None) -> str:
        """The name a frame binds: the binder's, or `it` without one."""
        return ast.IT if binder is None else binder.name

    def _visit_projection_body(
        self,
        items: list[ast.BodyItem],
        input_lqp: lqp.LQPNode,
        scope: Scope,
        binder: ast.Binder | None = None,
    ) -> tuple[lqp.ProjectionNode, dict[str, Span]]:
        """The body of `input.{items}`, evaluated per element of the input:
        an input frame for the element plus a growing output frame. Also
        the `by:` body of `group`. Returns the body's projection and, per
        output field, the span of the item that produced it."""
        input_type = input_lqp.output_type
        element_scope = self._element_scope(input_lqp, scope, binder)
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
                    for field_def in input_struct.fields:
                        if field_def.name in seen:
                            continue
                        access = input_frame.field_access(field_def.name)
                        assert access is not None
                        self._spans.setdefault(id(access), item.span)
                        out_fields.append(field_def)
                        seen.add(field_def.name)
                        spans[field_def.name] = item.span
                        output_frame.entries.append((field_def.name, access))
                case ast.StructItem(name=name, expr=expr):
                    if name in seen:
                        raise AnnotationError(f"duplicate output field {name!r}", item.span)
                    item_lqp = self.visit(expr, item_scope)
                    relative_type = relative_field_type(
                        item_lqp.output_type, input_type.cardinality
                    )
                    out_fields.append(FieldDef(name=name, field_type=relative_type))
                    seen.add(name)
                    spans[name] = item.span
                    output_frame.entries.append((name, item_lqp))

        output_type = NqlType(StructType(fields=tuple(out_fields)), input_type.cardinality)
        projection = lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(output_frame.entries),
            input=input_lqp if output_type.cardinality else None,
        )
        return projection, spans
