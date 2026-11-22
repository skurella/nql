import dataclasses
from collections.abc import Callable
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, singleton_message
from nql.functions.catalog import FunctionCatalog, builtin_functions
from nql.functions.declarations import Call, Parameter, Scoping
from nql.planner import ast, lqp
from nql.planner.arguments import bind_arguments
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.planner.scope import (
    BoundNameFrame,
    Guard,
    GuardFrame,
    InputFrame,
    SchemaFrame,
    Scope,
    StructFrame,
    active_guards,
    bound_name,
    context_cardinality,
    context_input,
    innermost_bound_name,
    resolve,
)
from nql.span import Span
from nql.types import (
    Alignment,
    BoolType,
    Cardinality,
    ElementType,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    effective_field_type,
    relative_field_type,
    same_element_shape,
)


class Builder:
    """Builds the LQP of a query in one walk over its AST, resolving names
    and checking types as it goes; a query that does not type-check raises
    `AnnotationError`. Each visit returns the node's LQP, and the node's type
    is that LQP's `output_type`: inside a context `K`, its cardinality starts
    with `K` (docs/scope.md).

    Per docs/lqp.md, the LQP is a single-tier DAG:

    - Sibling references inside a struct lower to direct
      edges into the bound node's already-built LQP.
    - Name references that cross the input frame of a projection, value
      projection or filter lower to a FieldAccessNode wrapping that input's
      LQP, one per frame and field.
    - The dot-access syntax (`.foo`) always lowers to a FieldAccessNode.
    - A name reference or literal whose value is at a shorter context than
      its own is wrapped in a LiftNode over the innermost input; a binary
      operator lifts an operand that is one value per row to the other
      operand. No other node lifts.

    Each visit, and each list function's `build`, checks what the query
    could get wrong about a node before it builds that node, so an LQP
    node's own invariants (`__post_init__`) never report a user's error.
    (`group` builds its key before checking the key's names: the key's
    errors come first, and its node does not depend on them.)

    No optimization passes run here; this is the literal AST-built form
    described in the design doc. Static-shortcut and CSE passes belong
    in later passes (none implemented yet).

    A Builder builds one query once: construct a fresh Builder per query."""

    def __init__(self, catalog: SchemaCatalog, functions: FunctionCatalog | None = None) -> None:
        self._catalog = catalog
        self._functions = functions if functions is not None else builtin_functions()
        # LQP for every AST node visited so far, keyed by `id(node)`, and for
        # a given function argument (`group`'s `by:`) its projection.
        self._built: dict[int, lqp.LQPNode] = {}
        # Source span for each LQP node: the first AST node that produced
        # it, or for nodes the builder adds itself (lifts, group keys, `*`
        # reads) the source they stand for.
        self._spans = _NodeSpans()
        # The nodes a function passed to `apply_argument` as `to` and `it`.
        # The builder gives a function's nodes the call's span only after its
        # `build` returns, so while the argument is applied these nodes may have no
        # span yet. A call nested in the argument must not give them its own
        # span.
        self._argument_inputs: set[lqp.LQPNode] = set()
        # Each guarded read, by the read node, the guard's condition and kind,
        # so a value read twice under one guard is guarded once. The entries
        # hold the nodes, so their `id`s stay in use.
        self._guards: dict[
            tuple[int, int, lqp.GuardKind], tuple[lqp.LQPNode, lqp.LQPNode, lqp.LQPNode]
        ] = {}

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
        return self._spans.get(node)

    def visit(self, node: ast.Expression, scope: Scope) -> lqp.LQPNode:
        """The LQP of `node`, evaluated once per row of the context `K`."""
        assert id(node) not in self._built, "AST node built twice"
        match node:
            case ast.Literal():
                result = self._visit_literal(node, scope)
            case ast.Struct():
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
            case ast.Coalesce():
                result = self._visit_coalesce(node, scope)
            case ast.AssertPresent():
                result = self._visit_assert_present(node, scope)
            case _:
                assert_never(node)
        # First wins: a node shared by a wrapper (`x.(e)` returns e's LQP)
        # keeps the inner span, and a sibling ref keeps its definition's.
        self._spans.setdefault(result, self._own_span(node))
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
        self._spans.setdefault(literal, node.span)
        return self._lift_to_context(literal, 0, scope, node.span)

    def _visit_field_access(self, node: ast.FieldAccess, scope: Scope) -> lqp.LQPNode:
        obj = self.visit(node.obj, scope)
        obj_type = obj.output_type
        if not isinstance(obj_type.element, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        obj_struct = obj_type.element
        if not obj_struct.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        return lqp.FieldAccessNode(
            output_type=effective_field_type(obj_struct.get_field(node.name).field_type, obj_type),
            producer=obj,
            field_name=node.name,
        )

    def _visit_binary_expr(self, node: ast.BinaryExpr, scope: Scope) -> lqp.LQPNode:
        """Both operands start with the context `K`. At least one must be at
        exactly `K`, one value per row; it is lifted to the other. Two
        operands that are both lists in each row are a type error: which of
        their elements pair is not decided by their cardinalities."""
        left = self.visit(node.left, scope)
        # Errors from the right side of `and` and `or` propagate only where the
        # left side, one value per row of the context, does not decide.
        context_depth = len(context_cardinality(scope))
        right_scope = scope
        if node.op in ("and", "or") and len(left.output_type.cardinality) == context_depth:
            kind = lqp.GuardKind.AND if node.op == "and" else lqp.GuardKind.OR
            right_scope = [*scope, GuardFrame(left, context_depth, kind)]
        right = self.visit(node.right, right_scope)
        if right_scope is not scope and len(right.output_type.cardinality) > context_depth:
            # A right side that is a list gives the result its shape, which
            # the guard would skip with it: the right side is not guarded.
            right = self._without_guard(right, left)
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
        # A null operand gives null: the result is optional wherever either
        # lifted operand is.
        optional = tuple(
            left_optional or right_optional
            for left_optional, right_optional in zip(
                lifted_left.output_type.optional, lifted_right.output_type.optional, strict=True
            )
        )
        return lqp.BinaryExprNode(
            output_type=NqlType(element_type, cardinality, optional),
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
            output_type=NqlType(element_type, operand_type.cardinality, operand_type.optional),
            op=operator,
            operand=operand,
        )

    def _visit_coalesce(self, node: ast.Coalesce, scope: Scope) -> lqp.LQPNode:
        """`x ?? fallback` (docs/types.md): per row of the context `K`, `x`
        is optional, and the fallback has `x`'s type apart from that
        outermost `?` and int/float. Neither side is lifted. The result is
        optional where the fallback is; lists past `K` take fresh
        alignments, since their elements come from either side."""
        value = self.visit(node.value, scope)
        # Errors from the fallback propagate only where the value is null.
        depth = len(context_cardinality(scope))
        fallback_scope = [*scope, GuardFrame(value, depth, lqp.GuardKind.COALESCE)]
        fallback = self.visit(node.fallback, fallback_scope)
        value_type = value.output_type
        fallback_type = fallback.output_type
        context = context_cardinality(scope)
        if not value_type.is_optional_at(depth):
            raise AnnotationError("'??' needs an optional value on its left", node.value.span)
        element = _coalesced_element(value_type, fallback_type, depth)
        if element is None:
            raise AnnotationError(
                "'??' fallback must have the type of the value apart from its '?'",
                node.fallback.span,
            )
        axes_past_context = len(value_type.cardinality) - depth
        return lqp.CoalesceNode(
            output_type=NqlType(
                element,
                (*context, *(Alignment() for _ in range(axes_past_context))),
                (
                    *value_type.optional[:depth],
                    fallback_type.optional[depth],
                    *value_type.optional[depth + 1 :],
                ),
            ),
            value=value,
            fallback=fallback,
            depth=depth,
            to_float=element != value_type.element or element != fallback_type.element,
        )

    def _visit_assert_present(self, node: ast.AssertPresent, scope: Scope) -> lqp.LQPNode:
        """`x!`: `x`, optional per row of the context `K`, made present."""
        operand = self.visit(node.operand, scope)
        depth = len(context_cardinality(scope))
        if not operand.output_type.is_optional_at(depth):
            raise AnnotationError("'!' needs an optional value", node.operand.span)
        return lqp.AssertPresentNode(
            output_type=operand.output_type.with_optional_at(depth, False),
            operand=operand,
            depth=depth,
        )

    def _visit_struct_literal(self, node: ast.Struct, scope: Scope) -> lqp.LQPNode:
        """A struct literal is a struct applied alone: once per row of its
        context K (`()` outside any), to `{}`. Its bound name, `it` without a
        binder, names the `{}`, and `*` expands nothing."""
        # `{}`, once per row of the context: what the literal `{}` builds.
        unit, _ = self._visit_struct([], scope, None)
        self._record_binder(node.binder, unit)
        bound_name_frame = BoundNameFrame(unit, bound_name=bound_name(node.binder))
        projection, _ = self._visit_struct(node.fields, [*scope, bound_name_frame], None)
        # `{}` spans its first read; unread, it is not in the plan.
        self._spans.setdefault(unit, node.span)
        return projection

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
                    # `resolve` finds `it` only in the innermost bound-name
                    # frame, and only when that frame binds `it`. If such a
                    # frame encloses the name, its binder has another name,
                    # which takes the place of `it`.
                    binder_name = innermost_bound_name(scope)
                    if binder_name is not None:
                        raise AnnotationError(
                            f"'it' is not bound here: the binder {binder_name!r} takes its place",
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
        self._spans.setdefault(stored, node.span)
        return self._lift_to_context(stored, zip_depth, scope, node.span)

    def _lift_to_context(
        self, stored: lqp.LQPNode, zip_depth: int, scope: Scope, span: Span
    ) -> lqp.LQPNode:
        """`stored`, the value of a name or literal, read in the context of
        `scope`: zipped with the first `zip_depth` axes of the context and
        broadcast over the rest; the lift's source is `span`. When
        `zip_depth` is the whole context, the value is already at the context
        and is returned unchanged."""
        guards = active_guards(scope)
        if zip_depth == len(context_cardinality(scope)):
            return self._guarded(stored, guards, span)
        donor = context_input(scope)
        assert donor is not None
        return self._lift(stored, self._guarded(donor, guards, span), zip_depth, span)

    def _without_guard(self, node: lqp.LQPNode, condition: lqp.LQPNode) -> lqp.LQPNode:
        """`node` with every GuardNode on `condition` replaced by its value."""
        memo: dict[int, lqp.LQPNode] = {}

        def rewrite(current: lqp.LQPNode) -> lqp.LQPNode:
            if id(current) in memo:
                return memo[id(current)]
            if isinstance(current, lqp.GuardNode) and current.condition is condition:
                result = rewrite(current.value)
            else:
                changes: dict[str, object] = {}
                for field in dataclasses.fields(current):
                    value = getattr(current, field.name)
                    if isinstance(value, lqp.AbstractLQPNode):
                        new = rewrite(cast(lqp.LQPNode, value))
                        if new is not value:
                            changes[field.name] = new
                    elif field.name == "fields":
                        pairs = cast(tuple[tuple[str, lqp.LQPNode], ...], value)
                        new_pairs = tuple((name, rewrite(child)) for name, child in pairs)
                        if any(a[1] is not b[1] for a, b in zip(pairs, new_pairs, strict=True)):
                            changes[field.name] = new_pairs
                result = dataclasses.replace(current, **changes) if changes else current
                span = self._spans.get(current)
                if result is not current and span is not None:
                    self._spans.setdefault(result, span)
            memo[id(current)] = result
            return result

        return rewrite(node)

    def _guarded(
        self,
        node: lqp.LQPNode,
        guards: list[Guard],
        span: Span,
    ) -> lqp.LQPNode:
        """`node`, read at the context `K` of a body that applies to only some
        of its rows, skipped in the rows each guard rules out."""
        for condition, kind, depth in guards:
            key = (id(node), id(condition), kind)
            if key not in self._guards:
                guarded = lqp.GuardNode(
                    output_type=node.output_type,
                    value=node,
                    condition=condition,
                    depth=depth,
                    kind=kind,
                )
                self._spans.setdefault(guarded, span)
                self._guards[key] = (node, condition, guarded)
            node = self._guards[key][2]
        return node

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
        donor_type = donor.output_type
        output_cardinality = donor_type.cardinality + producer_type.cardinality[zip_depth:]
        # The donor's levels are null where the donor's are, or, on the
        # zipped levels, the producer's; past them, the producer's value is
        # repeated, nulls included.
        output_optional = (
            *(
                donor_type.optional[level] or (level < zip_depth and producer_type.optional[level])
                for level in range(len(donor_type.cardinality))
            ),
            *producer_type.optional[zip_depth:],
        )
        lift = lqp.LiftNode(
            output_type=NqlType(producer_type.element, output_cardinality, output_optional),
            producer=producer,
            donor=donor,
            zip_depth=zip_depth,
        )
        self._spans[lift] = span
        return lift

    def _visit_call(self, node: ast.Call, scope: Scope) -> lqp.LQPNode:
        """
        A call resolves its name before its arguments, so the first unknown
        function in source order is reported. The arguments are checked
        against the function's parameters (`bind_arguments`) before any is
        visited. The function then types the call and builds its node
        (`ListFunction.build`), asking for each argument when it needs it;
        the builder builds it in the scoping its parameter declares.
        """
        # Resolve the function.
        function = self._functions.function(node.name)
        if function is None:
            raise AnnotationError(f"unknown function {node.name!r}", node.span)
        arguments: dict[str, ast.Expression] = bind_arguments(node, function)
        parameters: dict[str, Parameter] = {
            parameter.name: parameter
            for parameter in (*function.positional_parameters, *function.named_parameters)
        }
        # The parameters the call gives an argument for: the positional ones
        # and the named ones it writes. Every other argument is a default.
        given_parameters: set[str] = {
            *(parameter.name for parameter in function.positional_parameters),
            *(named_arg.name for named_arg in node.named_args),
        }
        # Per function argument applied so far, the span of the field that
        # produced each output field.
        function_spans: dict[str, dict[str, Span]] = {}
        builder = self

        class _Call(Call):
            """The call as `function.build` sees it; `self` is the call and
            `builder` the LQP builder."""

            @property
            def span(self) -> Span:
                return node.span

            @property
            def context(self) -> Cardinality:
                return context_cardinality(scope)

            def argument(self, name: str) -> lqp.LQPNode:
                assert parameters[name].scoping is Scoping.VALUE
                return builder.visit(arguments[name], scope)

            def uses_default_argument(self, name: str) -> bool:
                return name not in given_parameters

            def apply_argument(
                self,
                name: str,
                to: lqp.LQPNode,
                *,
                it: lqp.LQPNode | None = None,
            ) -> lqp.ProjectionNode:
                parameter = parameters[name]
                assert parameter.scoping is Scoping.FUNCTION
                builder._argument_inputs.add(to)
                if it is not None:
                    builder._argument_inputs.add(it)
                struct = arguments[name]
                if not isinstance(struct, ast.Struct):
                    raise AnnotationError(
                        f"'{name}:' must be a struct, e.g. {name}: {parameter.example}",
                        struct.span,
                    )
                # Applied to each element of `to`: an input frame for the
                # element, then, given `it`, one over `it` that takes its
                # rows from `to`. `*` expands the last, and the binder names
                # it.
                input_frames = [
                    InputFrame(to),
                    *([] if it is None else [InputFrame(it, donor=to)]),
                ]
                # The struct's input: the element, or the `it` given.
                input_frame = input_frames[-1]
                bound_name_frame = BoundNameFrame(
                    input_frame.input_lqp, bound_name=bound_name(struct.binder)
                )
                projection, spans = builder._visit_struct(
                    struct.fields,
                    [*scope, *input_frames, bound_name_frame],
                    input_frame,
                )
                builder._spans.setdefault(projection, struct.span)
                if it is not None:
                    # `it` spans its first read and, when the struct does not
                    # read it, the struct.
                    builder._spans.setdefault(it, struct.span)
                if name in given_parameters:
                    # A given argument has a type to show. A default is built
                    # from an AST that lives only during this call, so its
                    # `id` is not kept.
                    builder._built[id(struct)] = projection
                    builder._record_binder(struct.binder, input_frame.input_lqp)
                function_spans[name] = spans
                return projection

            def set_span(self, node: lqp.LQPNode, span: Span) -> None:
                builder._spans[node] = span

            def function_span(self, name: str, field: str) -> Span:
                return function_spans[name][field]

        # Every node built before the call has a span, except those that an
        # enclosing call is still building, which reach this call only through
        # `apply_argument`'s `to` and `it`.
        built_before_call = self._spans.nodes() | self._argument_inputs
        result = function.build(_Call())
        # The nodes the function built that no query text produced, such as
        # its own node, span the call.
        _CallSpanVisitor(self._spans, node.span, built_before_call).visit(result)
        # Every given argument is built, so its errors are reported and it has
        # a type to show.
        assert all(id(arguments[name]) in self._built for name in given_parameters)
        return result

    def _visit_filter(self, node: ast.Bracket, scope: Scope) -> lqp.LQPNode:
        return self._step(
            self.visit(node.obj, scope),
            scope,
            node.obj.span,
            lambda input_lqp: self._build_filter(node, input_lqp, scope),
        )

    def _build_filter(self, node: ast.Bracket, input_lqp: lqp.LQPNode, scope: Scope) -> lqp.LQPNode:
        input_type = input_lqp.output_type
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(context_cardinality(scope)):
            raise AnnotationError(
                singleton_message("filter", context_cardinality(scope)), node.obj.span
            )

        self._record_binder(node.binder, input_lqp)
        predicate_scope = self._element_scope(input_lqp, scope, node.binder)
        predicate = self.visit(node.expr, predicate_scope)
        predicate_type = predicate.output_type
        # The predicate starts with the input's cardinality; it must be one
        # bool per element, not a list per element.
        if len(predicate_type.cardinality) != len(input_cardinality):
            raise AnnotationError("filter predicate has incompatible cardinality", node.expr.span)
        if not isinstance(predicate_type.element, BoolType):
            raise AnnotationError("filter predicate must be bool", node.expr.span)
        if predicate_type.is_optional_at(len(input_cardinality)):
            raise AnnotationError(
                "filter predicate must be bool, not bool?; resolve it, e.g. [(x ?? 0) > 0]",
                node.expr.span,
            )
        # Output cardinality contract is documented on lqp.FilterNode.
        return lqp.FilterNode(
            output_type=NqlType(
                input_type.element, (*input_cardinality[:-1], Alignment()), input_type.optional
            ),
            input=input_lqp,
            predicate=predicate,
        )

    def _visit_pipe(self, node: ast.Pipe, scope: Scope) -> lqp.LQPNode:
        """`x | e` (docs/scope.md). Both sides are visited in the pipe's own
        context, so `x | it` types as `x`. A pipe has no node of its own: the
        bound name (`it` or the binder's) in the body is a direct edge to the
        input's LQP."""
        input_lqp = self.visit(node.input, scope)
        self._record_binder(node.binder, input_lqp)
        bound_name_frame = BoundNameFrame(input_lqp, bound_name=bound_name(node.binder))
        return self.visit(node.body, [*scope, bound_name_frame])

    def _visit_projection(self, node: ast.Projection, scope: Scope) -> lqp.LQPNode:
        return self._step(
            self.visit(node.obj, scope),
            scope,
            node.obj.span,
            lambda input_lqp: self._build_projection(node, input_lqp, scope),
        )

    def _build_projection(
        self, node: ast.Projection, input_lqp: lqp.LQPNode, scope: Scope
    ) -> lqp.LQPNode:
        self._record_binder(node.struct.binder, input_lqp)
        input_frame = InputFrame(input_lqp)
        bound_name_frame = BoundNameFrame(input_lqp, bound_name=bound_name(node.struct.binder))
        projection, _ = self._visit_struct(
            node.struct.fields, [*scope, input_frame, bound_name_frame], input_frame
        )
        return projection

    def _visit_value_projection(self, node: ast.ValueProjection, scope: Scope) -> lqp.LQPNode:
        """`input.(expr)`, typed like one projection field (docs/scope.md):
        `expr` is visited per element of the input, so its type starts with
        the input's cardinality. There is no node to assemble a struct: the
        value per element is its LQP."""

        def build(input_lqp: lqp.LQPNode) -> lqp.LQPNode:
            self._record_binder(node.binder, input_lqp)
            element_scope = self._element_scope(input_lqp, scope, node.binder)
            return self.visit(node.expr, element_scope)

        return self._step(self.visit(node.obj, scope), scope, node.obj.span, build)

    def _step(
        self,
        input_lqp: lqp.LQPNode,
        scope: Scope,
        input_span: Span,
        build: Callable[[lqp.LQPNode], lqp.LQPNode],
    ) -> lqp.LQPNode:
        """A step (`.{...}`, `.(e)` or `[p]`) on `input_lqp`, built by
        `build` from the input it binds. On an optional value, one per row
        of the context `K`, the step skips null (docs/types.md): `build`
        gets the input made present, and the result is null where the input
        is. On a list that is not optional the input is bound as it is, so
        its elements may be optional."""
        depth = len(context_cardinality(scope))
        input_type = input_lqp.output_type
        if not input_type.is_optional_at(depth):
            return build(input_lqp)
        present = lqp.SkipNullNode(
            output_type=input_type.with_optional_at(depth, False), input=input_lqp, depth=depth
        )
        self._spans.setdefault(present, input_span)
        result = build(present)
        return lqp.RestoreNullNode(
            output_type=result.output_type.with_optional_at(depth, True),
            value=result,
            mask=input_lqp,
            depth=depth,
        )

    @staticmethod
    def _element_scope(
        input_lqp: lqp.LQPNode, scope: Scope, binder: ast.Binder | None = None
    ) -> Scope:
        """The scope of a body evaluated once per element of `input_lqp`: a
        value projection's body or a filter predicate. It is `scope` plus an
        input frame that resolves the element's fields and a bound-name frame
        that binds the element to the binder's name, `it` without one
        (docs/scope.md)."""
        return [
            *scope,
            InputFrame(input_lqp),
            BoundNameFrame(input_lqp, bound_name=bound_name(binder)),
        ]

    def _record_binder(self, binder: ast.Binder | None, bound: lqp.LQPNode) -> None:
        """Keep the value a written binder names, so that `type_of(binder)`
        gives its type."""
        if binder is not None:
            self._built[id(binder)] = bound

    def _visit_struct(
        self, fields: list[ast.Field], scope: Scope, input_frame: InputFrame | None
    ) -> tuple[lqp.ProjectionNode, dict[str, Span]]:
        """A struct, of a struct literal, a projection or a function argument:
        one struct per row of the context `K` of `scope`, with a growing
        output frame in which each field sees the fields before it. The
        caller pushes the frames of what the struct is applied to: for a
        projection, an input frame for the element and a `BoundNameFrame`
        binding it; for a function argument, input frames and a
        `BoundNameFrame`; for a struct literal, a `BoundNameFrame` over `{}`
        (docs/scope.md). `*` expands the fields of
        `input_frame`'s input; without one, a struct literal's input is `{}`,
        and `*` expands nothing.

        Fields are stored relative to the context by dropping its axes: in
        context `(K,)`, a field `name: text @ (K,)` stores as `text @ ()`, and
        a nested field `orders: {...} @ (K, B)` as `{...} @ (B,)`.

        Returns the struct's projection and, per output field, the span of
        the field that produced it."""
        input_cardinality = context_cardinality(scope)
        projection_input = context_input(scope) if input_cardinality else None

        output_frame = StructFrame()
        field_scope: Scope = [*scope, output_frame]
        out_fields: list[FieldDef] = []
        seen: set[str] = set()
        spans: dict[str, Span] = {}

        def add(name: str, node: lqp.LQPNode, span: Span) -> None:
            field_type = relative_field_type(node.output_type, input_cardinality)
            out_fields.append(FieldDef(name=name, field_type=field_type))
            seen.add(name)
            spans[name] = span
            output_frame.entries.append((name, node))

        for field in fields:
            match field:
                case ast.Star():
                    if input_frame is None:
                        # `{}` has no fields.
                        continue
                    star_type = input_frame.input_lqp.output_type
                    if not isinstance(star_type.element, StructType):
                        raise AnnotationError("'*' needs a struct input to expand", field.span)
                    for field_def in star_type.element.fields:
                        if field_def.name in seen:
                            continue
                        access = input_frame.field_access(field_def.name)
                        assert access is not None
                        self._spans.setdefault(access, field.span)
                        add(field_def.name, access, field.span)
                case ast.NamedField(name=name, expr=expr):
                    if name in seen:
                        raise AnnotationError(f"duplicate field {name!r}", field.span)
                    add(name, self.visit(expr, field_scope), field.span)

        # One struct per row: null only where the rows' lists are.
        output_optional = (
            (*projection_input.output_type.optional[: len(input_cardinality)], False)
            if projection_input is not None
            else (False,)
        )
        output_type = NqlType(
            StructType(fields=tuple(out_fields)), input_cardinality, output_optional
        )
        projection = lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(output_frame.entries),
            input=projection_input,
        )
        return projection, spans


def _coalesced_element(
    value_type: NqlType, fallback_type: NqlType, depth: int
) -> ElementType | None:
    """The element type of `value ?? fallback` at a context of length
    `depth`, or None when the fallback does not have the value's type apart
    from its outermost `?` and int/float."""
    if len(value_type.cardinality) != len(fallback_type.cardinality):
        return None
    if value_type.optional[depth + 1 :] != fallback_type.optional[depth + 1 :]:
        return None
    match value_type.element, fallback_type.element:
        case (IntType(), FloatType()) | (FloatType(), IntType()):
            return FloatType()
        case value_element, fallback_element if same_element_shape(value_element, fallback_element):
            return value_element
        case _:
            return None


class _NodeSpans:
    """A span per LQP node, keyed by `id`. It holds each node it has a span
    for, so that no later node reuses the `id` of one the plan dropped."""

    def __init__(self) -> None:
        self._entries: dict[int, tuple[lqp.LQPNode, Span]] = {}

    def __contains__(self, node: lqp.LQPNode) -> bool:
        return id(node) in self._entries

    def __setitem__(self, node: lqp.LQPNode, span: Span) -> None:
        self._entries[id(node)] = (node, span)

    def setdefault(self, node: lqp.LQPNode, span: Span) -> None:
        self._entries.setdefault(id(node), (node, span))

    def get(self, node: lqp.LQPNode) -> Span | None:
        entry = self._entries.get(id(node))
        return None if entry is None else entry[1]

    def nodes(self) -> set[lqp.LQPNode]:
        """The nodes that have a span now."""
        return {node for node, _ in self._entries.values()}


class _CallSpanVisitor(LQPVisitor[None]):
    """Gives a call's span to the nodes its function built that have none. It
    visits the call's result and, through slots, the nodes it reads, but
    neither visits nor goes through the nodes in `built_before_call`: nodes
    that had a span before the call's function ran, and nodes an enclosing
    call's function is still building, which get that call's span when it
    returns. Nodes given a span during the call, such as its arguments'
    projections, are still visited."""

    def __init__(self, spans: _NodeSpans, span: Span, built_before_call: set[lqp.LQPNode]) -> None:
        super().__init__()
        self._spans = spans
        self._span = span
        self._built_before_call = built_before_call

    def visit(self, node: lqp.LQPNode) -> None:
        if node not in self._built_before_call:
            super().visit(node)

    def visit_node(self, node: lqp.LQPNode, slots: tuple[Slot, ...]) -> None:
        self._spans.setdefault(node, self._span)
