from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, UnsupportedError, singleton_message
from nql.functions.catalog import FunctionCatalog, builtin_functions
from nql.functions.declarations import Call, Parameter, Scoping
from nql.planner import ast, lqp
from nql.planner.arguments import bind_arguments
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.planner.scope import (
    BoundNameFrame,
    Context,
    FieldsFrame,
    SchemaFrame,
    Scope,
    StructFrame,
    bound_name,
    innermost_bound_name,
    resolve,
)
from nql.span import Span
from nql.types import (
    BoolType,
    ElementType,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    effective_field_type,
    is_optional_at,
    present_at,
    relative_field_type,
    same_element,
)
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted, same_cardinality


class Builder:
    """Builds the LQP of a query in one walk over its AST, resolving names
    and checking types as it goes; a query that does not type-check raises
    `AnnotationError`. Each visit returns the node's LQP, and the node's type
    is that LQP's `output_type`: inside a context `K`, its cardinality starts
    with `K` (docs/scope.md).

    Per docs/lqp.md, the LQP is a single-tier DAG:

    - Sibling references inside a struct lower to direct
      edges into the bound node's already-built LQP.
    - Name references that cross the fields frame of a projection, value
      projection or filter lower to a FieldAccessNode wrapping that input's
      LQP, one per frame and field.
    - The dot-access syntax (`.foo`) always lowers to a FieldAccessNode.
    - A name reference or literal whose value is at a shorter context than
      its own is wrapped in a LiftNode over the context's input; a binary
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

    def build(self, node: ast.Expression) -> lqp.LQPNode:
        return self.visit(node, [SchemaFrame(self._catalog)], Context(None))

    def lqp_of(self, node: ast.Node) -> lqp.LQPNode:
        """The LQP built for an AST node, lifted to its context."""
        return self._built[id(node)]

    def type_of(self, node: ast.Node) -> NqlType:
        """The type of a built AST node: its LQP's output type."""
        return self.lqp_of(node).output_type

    def source_span(self, node: lqp.LQPNode) -> Span | None:
        """The query text an LQP node came from, if this builder built it."""
        return self._spans.get(node)

    def visit(self, node: ast.Expression, scope: Scope, context: Context) -> lqp.LQPNode:
        """The LQP of `node`, evaluated once per row of `context`, with the
        names of `scope`."""
        assert id(node) not in self._built, "AST node built twice"
        assert same_cardinality(scope[-1].context.cardinality, context.cardinality), (
            "the innermost frame's names are paired with the context"
        )
        match node:
            case ast.Literal():
                result = self._visit_literal(node, scope, context)
            case ast.Struct():
                result = self._visit_struct_literal(node, scope, context)
            case ast.Path():
                result = self._visit_path(node, scope, context)
            case ast.BinaryExpr():
                result = self._visit_binary_expr(node, scope, context)
            case ast.UnaryExpr():
                result = self._visit_unary_expr(node, scope, context)
            case ast.Call():
                result = self._visit_call(node, scope, context)
            case ast.NameRef():
                result = self._visit_name_ref(node, scope, context)
            case ast.Pipe():
                result = self._visit_pipe(node, scope, context)
            case ast.Coalesce():
                result = self._visit_coalesce(node, scope, context)
            case ast.AssertPresent():
                result = self._visit_assert_present(node, scope, context)
            case _:
                assert_never(node)
        return self._record(node, result)

    def _record(self, node: ast.Expression | ast.Step, result: lqp.LQPNode) -> lqp.LQPNode:
        """Record `result` as the LQP of `node`. First span wins: a node
        shared by a wrapper (`x.(e)` returns e's LQP) keeps the inner span,
        and a sibling ref keeps its definition's."""
        self._spans.setdefault(result, self._own_span(node))
        self._built[id(node)] = result
        return result

    @staticmethod
    def _own_span(node: ast.Expression | ast.Step) -> Span:
        """The query text of `node` itself: a bracket or struct projection is
        its own `[...]` / `.{...}`, not its input."""
        match node:
            case ast.Bracket(suffix_span=span) | ast.StructProjection(suffix_span=span):
                return span
            case _:
                return node.span

    def _visit_literal(self, node: ast.Literal, scope: Scope, context: Context) -> lqp.LQPNode:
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
        literal = lqp.LiteralNode(
            output_type=NqlType(element_type, optional=False), value=node.value
        )
        self._spans.setdefault(literal, node.span)
        return self._lift_to_context(literal, 0, context, node.span)

    def _visit_path(self, node: ast.Path, scope: Scope, context: Context) -> lqp.LQPNode:
        """A path (docs/scope.md): each step is applied to each element of
        the path before it, in the path's own scope, so a step does not see
        the names of an earlier step's element. `path_lqp` is the LQP of the
        path so far, and the next step is evaluated once per row of its
        cardinality up to `depth`."""
        context_depth = len(context.cardinality)
        path_lqp = self.visit(node.start, scope, context)
        # The first step acts on the start's immediate elements, one axis past
        # the context, or on the start itself when it is a single value in
        # each row of the context.
        axes = len(path_lqp.output_type.cardinality)
        depth = context_depth + 1 if axes > context_depth else context_depth
        before = node.start.span
        for step in node.steps:
            assert id(step) not in self._built, "AST node built twice"

            # A step that binds the path's elements needs an input it supports;
            # field access skips null instead.
            match step:
                case ast.Bracket() if depth <= context_depth:
                    # A bracket filters the list the path is walking: it needs
                    # one in each row of the path's context.
                    raise AnnotationError(singleton_message("filter", context.cardinality), before)
                case ast.StructProjection() | ast.ValueProjection() | ast.Bracket():
                    self._check_step_input(path_lqp, context, before)
                case ast.FieldAccess():
                    pass

            # Build the step.
            match step:
                case ast.FieldAccess():
                    path_lqp = self._field_access(step, path_lqp)
                case ast.StructProjection(struct=struct):
                    step_context = self._step_context(path_lqp, depth, before)
                    path_lqp = self._struct_projection(struct, path_lqp, scope, step_context)
                case ast.ValueProjection():
                    step_context = self._step_context(path_lqp, depth, before)
                    path_lqp = self._value_projection(step, path_lqp, scope, step_context)
                case ast.Bracket():
                    step_context = self._step_context(path_lqp, depth, before)
                    path_lqp = self._filter(step, path_lqp, scope, step_context)
            self._record(step, path_lqp)
            before = step.span

            # The depth the next step is evaluated at: the immediate elements
            # of this step's result, one axis deeper, or the same rows when it
            # is a single value in each of them; a filter keeps the axes the
            # path is walking.
            match step:
                case ast.FieldAccess() | ast.StructProjection() | ast.ValueProjection():
                    axes = len(path_lqp.output_type.cardinality)
                    depth = depth + 1 if axes > depth else depth
                case ast.Bracket():
                    pass
        return path_lqp

    def _step_context(self, path_lqp: lqp.LQPNode, depth: int, span: Span) -> Context:
        """The context of a step over `path_lqp`, written at `span` and
        evaluated once per row of `path_lqp`'s cardinality up to `depth`: its
        input is `path_lqp` when that is all of its cardinality, and otherwise
        a donor, a projection without fields at that cardinality, one `{}` per
        row, so each field of the element is a list."""
        cardinality = path_lqp.output_type.cardinality
        if depth == len(cardinality):
            return Context(path_lqp)
        donor = lqp.ProjectionNode(
            output_type=NqlType(StructType(fields=()), cardinality[:depth], optional=False),
            fields=(),
            input=path_lqp,
        )
        self._spans.setdefault(donor, span)
        return Context(donor)

    def _field_access(self, node: ast.FieldAccess, obj: lqp.LQPNode) -> lqp.LQPNode:
        """The step `.name` applied to `obj`."""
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

    def _visit_binary_expr(
        self, node: ast.BinaryExpr, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """Both operands start with the context `K`. At least one must be at
        exactly `K`, one value per row; it is lifted to the other. Two
        operands that are both lists in each row are a type error: which of
        their elements pair is not decided by their cardinalities."""
        left = self.visit(node.left, scope, context)
        right = self.visit(node.right, scope, context)
        left_type = left.output_type
        right_type = right.output_type
        operator = self._functions.binary_operator(node.op)
        element_type = operator.resolve(left_type.element, right_type.element)
        if element_type is None:
            raise AnnotationError(f"operator '{node.op}' not supported for these types", node.span)
        depth = len(context.cardinality)
        assert same_cardinality(left_type.cardinality[:depth], context.cardinality)
        assert same_cardinality(right_type.cardinality[:depth], context.cardinality)
        left_is_list = len(left_type.cardinality) > depth
        right_is_list = len(right_type.cardinality) > depth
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
            # A null operand gives null. The lifted operands share their axes,
            # so only the element can differ.
            output_type=NqlType(
                element_type,
                cardinality,
                optional=lifted_left.output_type.optional or lifted_right.output_type.optional,
            ),
            op=operator,
            left=lifted_left,
            right=lifted_right,
        )

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope, context: Context) -> lqp.LQPNode:
        operand = self.visit(node.operand, scope, context)
        operand_type = operand.output_type
        operator = self._functions.unary_operator(node.op)
        element_type = operator.resolve(operand_type.element)
        if element_type is None:
            raise AnnotationError(f"unary '{node.op}' not supported for this type", node.span)
        return lqp.UnaryExprNode(
            output_type=NqlType(
                element_type, operand_type.cardinality, optional=operand_type.optional
            ),
            op=operator,
            operand=operand,
        )

    def _visit_coalesce(self, node: ast.Coalesce, scope: Scope, context: Context) -> lqp.LQPNode:
        """`x ?? fallback` (docs/types.md): per row of the context `K`, `x`
        is optional, and the fallback has `x`'s element type or the other of
        int and float. The result is optional where the fallback is."""
        value = self.visit(node.value, scope, context)
        fallback = self.visit(node.fallback, scope, context)
        value_type = value.output_type
        fallback_type = fallback.output_type
        depth = len(context.cardinality)

        # The value must be optional per row of the context.
        if not is_optional_at(value_type, depth):
            raise AnnotationError("'??' needs an optional value on its left", node.value.span)

        mismatch = AnnotationError(
            "'??' fallback must have the type of the value on its left", node.fallback.span
        )
        value_is_list = len(value_type.cardinality) > depth
        fallback_is_list = len(fallback_type.cardinality) > depth

        # One value and a list never match.
        if value_is_list != fallback_is_list:
            raise mismatch

        # Two lists: the result would need a fresh alignment, not implemented yet.
        if value_is_list:
            raise UnsupportedError("'??' on lists is not supported yet", node.span)

        # The element: the same on both sides, or float where one is int and the other float.
        match value_type.element, fallback_type.element:
            case (IntType(), FloatType()) | (FloatType(), IntType()):
                element: ElementType = FloatType()
                to_float = True
            case value_element, fallback_element if same_element(value_element, fallback_element):
                element = value_element
                to_float = False
            case _:
                raise mismatch
        return lqp.CoalesceNode(
            output_type=NqlType(element, value_type.cardinality, optional=fallback_type.optional),
            value=value,
            fallback=fallback,
            to_float=to_float,
        )

    def _visit_assert_present(
        self, node: ast.AssertPresent, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """`x!`: `x`, optional per row of the context `K`, made present
        there."""
        operand = self.visit(node.operand, scope, context)
        depth = len(context.cardinality)
        if not is_optional_at(operand.output_type, depth):
            raise AnnotationError("'!' needs an optional value", node.operand.span)
        return lqp.AssertPresentNode(
            output_type=present_at(operand.output_type, depth),
            operand=operand,
            depth=depth,
        )

    def _visit_struct_literal(
        self, node: ast.Struct, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """A struct literal is a struct applied alone: once per row of its
        context K (`()` outside any), to `{}`. Its bound name, `it` without a
        binder, names the `{}`, and `*` expands nothing."""
        # `{}`, once per row of the context: what the literal `{}` builds.
        unit, _ = self._visit_struct([], scope, context, None)
        self._record_binder(node.binder, unit)
        bound_name_frame = BoundNameFrame(unit, context, bound_name=bound_name(node.binder))
        projection, _ = self._visit_struct(node.fields, [*scope, bound_name_frame], context, None)
        # `{}` spans its first read; unread, it is not in the plan.
        self._spans.setdefault(unit, node.span)
        return projection

    def _visit_name_ref(self, node: ast.NameRef, scope: Scope, context: Context) -> lqp.LQPNode:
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
        assert zip_depth <= len(context.cardinality)
        assert zip_depth <= len(stored.output_type.cardinality)
        self._spans.setdefault(stored, node.span)
        return self._lift_to_context(stored, zip_depth, context, node.span)

    def _lift_to_context(
        self, stored: lqp.LQPNode, zip_depth: int, context: Context, span: Span
    ) -> lqp.LQPNode:
        """`stored`, the value of a name or literal, read in `context`:
        zipped with the first `zip_depth` axes of the context and broadcast
        over the rest; the lift's source is `span`. When `zip_depth` is the
        whole context, the value is already at the context and is returned
        unchanged."""
        if zip_depth == len(context.cardinality):
            return stored
        assert context.input is not None
        return self._lift(stored, context.input, zip_depth, span)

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
            # A lift repeats values: the element is optional where the
            # producer's is.
            output_type=NqlType(
                producer_type.element, output_cardinality, optional=producer_type.optional
            ),
            producer=producer,
            donor=donor,
            zip_depth=zip_depth,
        )
        self._spans[lift] = span
        return lift

    def _visit_call(self, node: ast.Call, scope: Scope, context: Context) -> lqp.LQPNode:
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
                return context.cardinality

            def argument(self, name: str) -> lqp.LQPNode:
                assert parameters[name].scoping is Scoping.VALUE
                return builder.visit(arguments[name], scope, context)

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
                # Applied to each element of `to`, in the context of `to`: a
                # fields frame for the element, then, given `it`, one over
                # `it`, paired with the same rows. `*` expands the last, and
                # the binder names it.
                argument_context = Context(to)
                fields_frames = [
                    FieldsFrame(to, argument_context),
                    *([] if it is None else [FieldsFrame(it, argument_context)]),
                ]
                # The struct's input: the element, or the `it` given.
                fields_frame = fields_frames[-1]
                bound_name_frame = BoundNameFrame(
                    fields_frame.input_lqp, argument_context, bound_name=bound_name(struct.binder)
                )
                projection, spans = builder._visit_struct(
                    struct.fields,
                    [*scope, *fields_frames, bound_name_frame],
                    argument_context,
                    fields_frame,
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
                    builder._record_binder(struct.binder, fields_frame.input_lqp)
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

    def _filter(
        self, node: ast.Bracket, input_lqp: lqp.LQPNode, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """The bracket `[p]` over `input_lqp`: it filters the last of the
        axes the path is walking, with `p` evaluated once per row of
        `context`, the step's."""
        input_type = input_lqp.output_type
        input_cardinality = input_type.cardinality
        depth = len(context.cardinality)

        self._record_binder(node.binder, input_lqp)
        predicate_scope = self._element_scope(input_lqp, scope, context, node.binder)
        predicate = self.visit(node.expr, predicate_scope, context)
        predicate_type = predicate.output_type
        # The predicate starts with the context's axes; it must be one bool
        # per row of them, not a list per row.
        if len(predicate_type.cardinality) != depth:
            raise AnnotationError(
                "filter predicate has incompatible cardinality: it's a list for each element",
                node.expr.span,
            )
        if not isinstance(predicate_type.element, BoolType):
            raise AnnotationError("filter predicate must be bool", node.expr.span)
        if predicate_type.optional:
            raise AnnotationError("filter predicate must be bool, not bool?", node.expr.span)
        # Output cardinality contract is documented on lqp.FilterNode.
        return lqp.FilterNode(
            # The filter keeps the elements as they are, and the filtered list
            # may be null where the input's is.
            output_type=NqlType(
                input_type.element,
                (
                    *input_cardinality[: depth - 1],
                    Axis(Alignment(Minted.ROWS), optional=input_cardinality[depth - 1].optional),
                    *input_cardinality[depth:],
                ),
                optional=input_type.optional,
            ),
            input=input_lqp,
            predicate=predicate,
        )

    def _visit_pipe(self, node: ast.Pipe, scope: Scope, context: Context) -> lqp.LQPNode:
        """`x | e` (docs/scope.md). Both sides are visited in the pipe's own
        context, so `x | it` types as `x`. A pipe has no node of its own: the
        bound name (`it` or the binder's) in the body is a direct edge to the
        input's LQP."""
        input_lqp = self.visit(node.input, scope, context)
        self._record_binder(node.binder, input_lqp)
        bound_name_frame = BoundNameFrame(input_lqp, context, bound_name=bound_name(node.binder))
        return self.visit(node.body, [*scope, bound_name_frame], context)

    def _struct_projection(
        self, struct: ast.Struct, input_lqp: lqp.LQPNode, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """The step `.{...}`: `struct` applied to each element of
        `input_lqp`, once per row of `context`, the step's."""
        self._record_binder(struct.binder, input_lqp)
        fields_frame = FieldsFrame(input_lqp, context)
        bound_name_frame = BoundNameFrame(input_lqp, context, bound_name=bound_name(struct.binder))
        projection, _ = self._visit_struct(
            struct.fields, [*scope, fields_frame, bound_name_frame], context, fields_frame
        )
        return projection

    def _value_projection(
        self, node: ast.ValueProjection, input_lqp: lqp.LQPNode, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """The step `.(expr)`, typed like one projection field (docs/scope.md):
        `expr` is visited once per row of `context`, the step's, so its type
        starts with the context's cardinality. There is no node to assemble a
        struct: the value per element is its LQP."""
        self._record_binder(node.binder, input_lqp)
        element_scope = self._element_scope(input_lqp, scope, context, node.binder)
        return self.visit(node.expr, element_scope, context)

    @staticmethod
    def _check_step_input(input_lqp: lqp.LQPNode, context: Context, span: Span) -> None:
        """The input of a projection or filter is not optional at the context
        `K`, and has no optional inner list: skipping null, and binding `it`
        to each optional inner list (docs/types.md), are not supported yet. A
        list that is not optional may have optional elements; the projection
        or filter binds each as it is."""
        input_type = input_lqp.output_type
        depth = len(context.cardinality)
        if is_optional_at(input_type, depth):
            raise UnsupportedError(
                "projections and filters on an optional value are not supported yet", span
            )
        if any(axis.optional for axis in input_type.cardinality[depth + 1 :]):
            raise UnsupportedError(
                "projections and filters on a list of optional lists are not supported yet", span
            )

    @staticmethod
    def _element_scope(
        input_lqp: lqp.LQPNode, scope: Scope, context: Context, binder: ast.Binder | None
    ) -> Scope:
        """The scope of a body evaluated once per element of `input_lqp`, per
        row of `context`: a value projection's body or a filter predicate. It
        is `scope` plus a fields frame, which resolves the element's fields,
        and a bound-name frame that binds the element to the binder's name,
        `it` without one (docs/scope.md)."""
        return [
            *scope,
            FieldsFrame(input_lqp, context),
            BoundNameFrame(input_lqp, context, bound_name=bound_name(binder)),
        ]

    def _record_binder(self, binder: ast.Binder | None, bound: lqp.LQPNode) -> None:
        """Keep the value a written binder names, so that `type_of(binder)`
        gives its type."""
        if binder is not None:
            self._built[id(binder)] = bound

    def _visit_struct(
        self,
        fields: list[ast.Field],
        scope: Scope,
        context: Context,
        fields_frame: FieldsFrame | None,
    ) -> tuple[lqp.ProjectionNode, dict[str, Span]]:
        """A struct, of a struct literal, a projection or a function argument:
        one struct per row of `context`, with a growing output frame in which
        each field sees the fields before it. The caller pushes the frames of
        what the struct is applied to: for a projection, a fields frame for
        the element and a `BoundNameFrame` binding it; for a function
        argument, fields frames and a `BoundNameFrame`; for a struct literal,
        a `BoundNameFrame` over `{}` (docs/scope.md). `*` expands the fields
        of `fields_frame`; without one, a struct literal's input is `{}`, and
        `*` expands nothing.

        Fields are stored relative to the context by dropping its axes: in
        context `(K,)`, a field `name: text @ (K,)` stores as `text @ ()`, and
        a nested field `orders: {...} @ (K, B)` as `{...} @ (B,)`.

        Returns the struct's projection and, per output field, the span of
        the field that produced it."""
        input_cardinality = context.cardinality
        projection_input = context.input if input_cardinality else None

        output_frame = StructFrame(context)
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
                    if fields_frame is None:
                        # `{}` has no fields.
                        continue
                    star_type = fields_frame.input_lqp.output_type
                    if not isinstance(star_type.element, StructType):
                        raise AnnotationError("'*' needs a struct input to expand", field.span)
                    for field_def in star_type.element.fields:
                        if field_def.name in seen:
                            continue
                        access = fields_frame.field_access(field_def.name)
                        assert access is not None
                        self._spans.setdefault(access, field.span)
                        add(field_def.name, access, field.span)
                case ast.NamedField(name=name, expr=expr):
                    if name in seen:
                        raise AnnotationError(f"duplicate field {name!r}", field.span)
                    add(name, self.visit(expr, field_scope, context), field.span)

        output_type = NqlType(
            StructType(fields=tuple(out_fields)), input_cardinality, optional=False
        )
        projection = lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(output_frame.entries),
            input=projection_input,
        )
        return projection, spans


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
