from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, UnsupportedError
from nql.functions import default_catalog as default_function_catalog
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import (
    Argument,
    Call,
    ListFunction,
    Parameter,
    ScalarFunction,
    Scoping,
)
from nql.planner import ast, lqp
from nql.planner.arguments import bind_arguments, bind_scalar_arguments
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.planner.scope import (
    BoundNameFrame,
    Context,
    InputField,
    InputFrame,
    OutputFrame,
    Scope,
    bound_name,
    innermost_bound_frame,
    innermost_bound_name,
    resolve,
)
from nql.span import Span
from nql.types import default_catalog
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import BOOL, FieldDef, StructType
from nql.types.type import (
    NqlType,
    cardinality_of,
    common_type,
    effective_field_type,
    element_kind,
    element_of,
    is_optional_at,
    present_at,
    relative_field_type,
    same_kind,
    struct_element,
    wrap,
)


class Builder:
    """Builds the LQP of a query in one walk over its AST, resolving names
    and checking types as it goes; a query that does not type-check raises
    `AnnotationError`. Each visit returns the node's LQP, and the node's type
    is that LQP's `output_type`: inside a context `K`, its cardinality starts
    with `K` (docs/implementation/lifts.md).

    Per docs/implementation/lqp.md, the LQP is a single-tier DAG:

    - Sibling references inside a struct lower to direct
      edges into the bound node's already-built LQP.
    - Name references that cross the input frame of a projection, value
      projection or filter lower to a FieldAccessNode wrapping that input's
      LQP.
    - The dot-access syntax (`.foo`) always lowers to a FieldAccessNode.
    - There is one FieldAccessNode per producer and field, however the
      query reads the field (`_field_access`).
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

    The type catalog gives literals their types and values, and its conversions
    declared implicit are the casts the builder inserts: where the signature
    chosen for an operator or aggregate takes another element type than an
    argument has, and on the side of `??` whose element converts to the
    other's (`_cast`). The default function catalog's signatures name the
    default type catalog's constants, so another type catalog's literals
    would fit no operator.

    A Builder builds one query once: construct a fresh Builder per query."""

    def __init__(
        self,
        catalog: SchemaCatalog,
        functions: FunctionCatalog | None = None,
        type_catalog: TypeCatalog | None = None,
    ) -> None:
        self._catalog = catalog
        self._functions = (
            functions if functions is not None else default_function_catalog.FUNCTION_CATALOG
        )
        self._type_catalog = (
            type_catalog if type_catalog is not None else default_catalog.TYPE_CATALOG
        )
        # LQP for every AST node visited so far, keyed by `id(node)`, and for
        # a given function argument (`group`'s `by:`) its projection.
        self._built: dict[int, lqp.LQPNode] = {}
        # Source span for each LQP node: the first AST node that produced
        # it, or for nodes the builder adds itself (lifts, group keys, `*`
        # reads) the source they stand for.
        self._spans = _NodeSpans()
        # The read of each field of each producer built so far: one node per
        # producer and field (`_field_access`). An early optimization, for
        # more concise unoptimized plans; correctness does not need it.
        self._field_accesses: dict[tuple[lqp.LQPNode, str], lqp.FieldAccessNode] = {}
        # The nodes a function passed to `apply_argument` as `to` and `it`.
        # The builder gives a function's nodes the call's span only after its
        # `build` returns, so while the argument is applied these nodes may have no
        # span yet. A call nested in the argument must not give them its own
        # span.
        self._argument_inputs: set[lqp.LQPNode] = set()

    def build(self, node: ast.Expression) -> lqp.LQPNode:
        return self.visit(node, Scope.root(self._catalog, self._type_catalog))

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
        """The LQP of `node`, evaluated once per row of the context `K` of
        `scope`."""
        assert id(node) not in self._built, "AST node built twice"
        match node:
            case ast.Literal():
                result = self._visit_literal(node, scope)
            case ast.Struct():
                result = self._visit_struct_literal(node, scope)
            case ast.ListLiteral():
                result = self._visit_list_literal(node, scope)
            case ast.Dot():
                result = self._visit_dot(node, scope)
            case ast.Bracket():
                result = self._visit_bracket(node, scope)
            case ast.FieldAccess():
                result = self._visit_field_access(node, self._dot_source(scope))
            case ast.StructProjection(struct=struct):
                source = self._dot_source(scope)
                result = self._struct_projection(struct, source, scope)
            case ast.ValueProjection():
                source = self._dot_source(scope)
                result = self._value_projection(node, source, scope)
            case ast.BinaryExpr():
                result = self._visit_binary_expr(node, scope)
            case ast.UnaryExpr():
                result = self._visit_unary_expr(node, scope)
            case ast.Call():
                result = self._visit_call(node, scope)
            case ast.NameRef():
                result = self._visit_name_ref(node, scope)
            case ast.Pipe():
                result = self._visit_pipe(node, scope)
            case ast.Coalesce():
                result = self._visit_coalesce(node, scope)
            case ast.AssertPresent():
                result = self._visit_assert_present(node, scope)
            case _:
                assert_never(node)
        return self._record(node, result)

    def _record(self, node: ast.Expression, result: lqp.LQPNode) -> lqp.LQPNode:
        """Record `result` as the LQP of `node`. First span wins: a node
        shared by a wrapper (`x.(e)` returns e's LQP) keeps the inner span,
        and a sibling ref keeps its definition's."""
        self._spans.setdefault(result, self._own_span(node))
        self._built[id(node)] = result
        return result

    @staticmethod
    def _own_span(node: ast.Expression) -> Span:
        """The query text of `node` itself: a bracket or struct projection is
        its own `[...]` / `.{...}`, not its input."""
        match node:
            case ast.Bracket(suffix_span=span) | ast.StructProjection(suffix_span=span):
                return span
            case _:
                return node.span

    def _visit_literal(self, node: ast.Literal, scope: Scope) -> lqp.LQPNode:
        """A literal is one value, lifted to the context `K` with zip depth 0:
        the same value in every row."""
        match node.form:
            case "bool":
                output_type, value = NqlType(BOOL, optional=False), node.value
            case "int" | "float" | "text" as form:
                output_type, value = self._type_catalog.literal(form, node.value)
        literal = lqp.LiteralNode(output_type=output_type, value=value)
        self._spans.setdefault(literal, node.span)
        return self._lift_to_context(literal, 0, scope.context, node.span)

    def _visit_dot(self, node: ast.Dot, scope: Scope) -> lqp.LQPNode:
        """`source.body` (docs/language/steps.md): `body` is built once per immediate
        element of `source`, one axis past the context `K` when `source` is
        a list there, or once per row of `K` when it is one value. Its first
        step applies to that element, which the dot binds to `it`: `.f` is
        `it.f`. The dot gives no other names, so a step sees only the names
        of the element it is applied to."""
        source = self.visit(node.source, scope)
        context_depth = len(scope.context.cardinality)
        is_list = len(cardinality_of(source.output_type)) > context_depth
        body_context = self._step_context(
            source, context_depth + 1 if is_list else context_depth, node.source.span
        )
        # The step written with the dot needs a source it supports.
        self._check_step_input(source, scope.context, node.source.span)
        return self.visit(node.body, scope.enter(body_context, BoundNameFrame(source)))

    def _visit_bracket(self, node: ast.Bracket, scope: Scope) -> lqp.LQPNode:
        """`operand[p]` filters `operand`, which must be a list in each row
        of the context `K`: `p` is evaluated once per element, one axis past
        `K`. In a dot's body the operand is what the step on its left gives,
        so `xs.f[p]` is `xs.(f[p])`."""
        operand = self.visit(node.operand, scope)
        context_depth = len(scope.context.cardinality)

        # The operand must be a list in each row of `K`, of a kind filters
        # support.
        if len(cardinality_of(operand.output_type)) <= context_depth:
            raise AnnotationError(
                "filter requires a list, but what it follows is a single value", node.operand.span
            )
        self._check_step_input(operand, scope.context, node.operand.span)

        # Build the predicate once per element.
        predicate_context = self._step_context(operand, context_depth + 1, node.operand.span)
        return self._filter(node, operand, scope, predicate_context)

    @staticmethod
    def _dot_source(scope: Scope) -> lqp.LQPNode:
        """The source of the dot whose body is being built in `scope`, which
        the step written with that dot is applied to: in `x.a[p].b`, the
        value of `x` for `.a`. `_visit_dot` binds it to `it` in the frame it
        pushes last, and nothing is pushed between a dot and its step."""
        _, frame = scope.records[-1]
        match frame:
            case BoundNameFrame(input_lqp=source, bound_name=ast.IT):
                return source
            case _:
                raise AssertionError("a step outside a dot's body")

    def _step_context(self, input_lqp: lqp.LQPNode, depth: int, span: Span) -> Context:
        """The context of what is built once per row of `input_lqp`'s
        cardinality up to `depth`, `input_lqp` being written at `span`: a
        dot's body or a filter predicate. Its input is `input_lqp` when that
        is all of its cardinality, and otherwise a donor, a projection
        without fields at that cardinality, one `{}` per row, so each field of
        the element is a list. A function's struct argument applied to each
        element of a list (`sort`'s `by:`) is built in it too."""
        cardinality = cardinality_of(input_lqp.output_type)
        if depth == len(cardinality):
            return Context(input_lqp)
        donor = lqp.ProjectionNode(
            output_type=wrap(NqlType(StructType(fields=()), optional=False), cardinality[:depth]),
            fields=(),
            input=input_lqp,
        )
        self._spans.setdefault(donor, span)
        return Context(donor)

    def _visit_field_access(self, node: ast.FieldAccess, obj: lqp.LQPNode) -> lqp.LQPNode:
        """The step `.name` applied to `obj`."""
        obj_type = obj.output_type
        obj_struct = element_kind(obj_type)
        if not isinstance(obj_struct, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        if not obj_struct.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        return self._field_access(obj, node.name)

    def _field_access(self, producer: lqp.LQPNode, field_name: str) -> lqp.FieldAccessNode:
        """The read of field `field_name` of `producer`'s element: one node per
        producer and field, however the query reads it (a name, `it.f`,
        `.f`, `*`)."""
        key = (producer, field_name)
        if key not in self._field_accesses:
            producer_struct = struct_element(producer.output_type)
            self._field_accesses[key] = lqp.FieldAccessNode(
                output_type=effective_field_type(
                    producer_struct.get_field(field_name).field_type, producer.output_type
                ),
                producer=producer,
                field_name=field_name,
            )
        return self._field_accesses[key]

    def _visit_binary_expr(self, node: ast.BinaryExpr, scope: Scope) -> lqp.LQPNode:
        """`left op right`: a call of the scalar function the catalog has
        for the symbol, with two arguments (`ScalarFunction.build`)."""
        function = self._operator(node.op, 2, node.span)
        return self._scalar_call(function, (node.left, node.right), node.span, scope)

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope) -> lqp.LQPNode:
        """`op operand`: a call of the scalar function the catalog has for
        the symbol, with one argument."""
        function = self._operator(node.op, 1, node.span)
        return self._scalar_call(function, (node.operand,), node.span, scope)

    def _operator(self, symbol: str, arity: int, span: Span) -> ScalarFunction:
        """The scalar function the catalog has for an operator's symbol or
        keyword, with a signature for `arity` operands (`-` has both)."""
        kind = "unary operator" if arity == 1 else "operator"
        match self._functions.function(symbol):
            case ScalarFunction() as function:
                pass
            case _:
                raise AnnotationError(f"unknown {kind} {symbol!r}", span)
        if arity not in function.arities:
            raise AnnotationError(f"unknown {kind} {symbol!r}", span)
        return function

    def _scalar_call(
        self,
        function: ScalarFunction,
        arguments: tuple[ast.Expression, ...],
        span: Span,
        scope: Scope,
    ) -> lqp.LQPNode:
        """A call of a scalar function, its arguments built in order in
        `scope` when the function asks for them. Every node it builds besides
        its result has a span: casts and lifts take their argument's, and
        `visit` records the result's."""
        builder = self

        class _ScalarCall(Call):
            """The call as `function.build` sees it."""

            @property
            def span(self) -> Span:
                return span

            @property
            def context(self) -> Cardinality:
                return scope.context.cardinality

            @property
            def type_catalog(self) -> TypeCatalog:
                return builder._type_catalog

            def positional_arguments(self) -> tuple[Argument, ...]:
                return tuple(
                    Argument(builder.visit(argument, scope), argument.span)
                    for argument in arguments
                )

            def cast(
                self, operand: lqp.LQPNode, conversion: Conversion, span: Span
            ) -> lqp.CastNode:
                return builder._cast(operand, conversion, span)

            def lift(self, producer: lqp.LQPNode, donor: lqp.LQPNode, span: Span) -> lqp.LQPNode:
                return builder._lift_operand(producer, donor, span)

            def argument(self, name: str) -> Argument:
                raise AssertionError(f"a scalar function has no parameter {name!r}")

            def uses_default_argument(self, name: str) -> bool:
                raise AssertionError(f"a scalar function has no parameter {name!r}")

            def apply_argument(
                self,
                name: str,
                to: lqp.LQPNode,
                *,
                it: lqp.LQPNode | None = None,
            ) -> lqp.ProjectionNode:
                raise AssertionError(f"a scalar function has no parameter {name!r}")

            def set_span(self, node: lqp.LQPNode, span: Span) -> None:
                builder._spans[node] = span

            def function_span(self, name: str, field: str) -> Span:
                raise AssertionError(f"a scalar function has no parameter {name!r}")

        result = function.build(_ScalarCall())
        # Every argument is built, so its errors are reported and it has a
        # type to show.
        assert all(id(argument) in self._built for argument in arguments)
        return result

    def _visit_coalesce(self, node: ast.Coalesce, scope: Scope) -> lqp.LQPNode:
        """`x ?? fallback` (docs/language/resolving-optional-values.md): per
        row of the context `K`, `x` is optional, and the fallback has `x`'s
        element type, or one side's element converts to the other's by a
        conversion declared implicit, and that side is cast. The result is
        optional where the fallback is."""
        value = self.visit(node.value, scope)
        fallback = self.visit(node.fallback, scope)
        value_type = value.output_type
        fallback_type = fallback.output_type
        depth = len(scope.context.cardinality)

        # The value must be optional per row of the context.
        if not is_optional_at(value_type, depth):
            raise AnnotationError("'??' needs an optional value on its left", node.value.span)

        mismatch = AnnotationError(
            "'??' fallback must have the type of the value on its left", node.fallback.span
        )
        value_is_list = len(cardinality_of(value_type)) > depth
        fallback_is_list = len(cardinality_of(fallback_type)) > depth

        # One value and a list never match.
        if value_is_list != fallback_is_list:
            raise mismatch

        # Two lists: the result would need a fresh alignment, not implemented yet.
        if value_is_list:
            raise UnsupportedError("'??' on lists is not supported yet", node.span)

        # The element: the same on both sides, or the side whose element
        # converts to the other's by an implicit conversion is cast.
        value_element = element_kind(value_type)
        fallback_element = element_kind(fallback_type)
        if not same_kind(value_element, fallback_element):
            to_fallback = self._type_catalog.implicit_conversion(value_element, fallback_element)
            to_value = self._type_catalog.implicit_conversion(fallback_element, value_element)
            match to_fallback, to_value:
                case Conversion(), Conversion():
                    raise AnnotationError(
                        "'??' is ambiguous for these types: each side converts to the other",
                        node.span,
                    )
                case Conversion() as conversion, None:
                    value = self._cast(value, conversion, node.value.span)
                case None, Conversion() as conversion:
                    fallback = self._cast(fallback, conversion, node.fallback.span)
                case _:
                    raise mismatch
        return lqp.CoalesceNode(
            output_type=wrap(
                NqlType(
                    element_kind(fallback.output_type),
                    optional=element_of(fallback_type).optional,
                ),
                cardinality_of(value_type),
            ),
            value=value,
            fallback=fallback,
        )

    def _visit_assert_present(self, node: ast.AssertPresent, scope: Scope) -> lqp.LQPNode:
        """`x!`: `x`, optional per row of the context `K`, made present
        there."""
        operand = self.visit(node.operand, scope)
        depth = len(scope.context.cardinality)
        if not is_optional_at(operand.output_type, depth):
            raise AnnotationError("'!' needs an optional value", node.operand.span)
        return lqp.AssertPresentNode(
            output_type=present_at(operand.output_type, depth),
            operand=operand,
            depth=depth,
        )

    def _visit_struct_literal(self, node: ast.Struct, scope: Scope) -> lqp.LQPNode:
        """A struct literal is one struct per row of its context K (`()`
        outside any). It binds nothing: `it` and every other name in it
        resolve as around it, and `*` expands the fields of the value bound
        around it."""
        if node.binder is not None:
            raise AnnotationError("a struct literal takes no binder", node.binder.span)
        projection, _ = self._visit_struct(node.fields, scope)
        return projection

    def _visit_list_literal(self, node: ast.ListLiteral, scope: Scope) -> lqp.LQPNode:
        """`[e1, e2, ...]` is one list per row of its context `K`: each element
        is evaluated in `K`, and the list mints a fresh alignment. The
        elements have the same type apart from `?`, and the list's element
        is optional wherever one of them is (docs/language/lists.md)."""
        if not node.elements:
            raise AnnotationError("'[]' has no element type", node.span)
        elements = [self.visit(element, scope) for element in node.elements]

        # The elements' types past `K` have a common type.
        context = scope.context.cardinality
        element_types = [relative_field_type(element.output_type, context) for element in elements]
        common = common_type(element_types, Minted.LITERAL)
        if common is None:
            raise AnnotationError("the list literal's elements have different types", node.span)

        # One list per row of `K`, holding their common type.
        list_axis = Axis(Alignment(Minted.LITERAL), optional=False)
        return lqp.ListLiteralNode(
            output_type=wrap(common, (*context, list_axis)),
            elements=tuple(elements),
            depth=len(context),
        )

    def _visit_name_ref(self, node: ast.NameRef, scope: Scope) -> lqp.LQPNode:
        """A name is paired with the rows of the context of the frame it
        resolves in, and broadcast over the rest of the current context `K`
        (docs/implementation/lifts.md). Its value, stored at cardinality `c` in a frame whose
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
        resolution, resolution_context = resolved
        match resolution:
            case InputField(producer=producer, field_name=field_name):
                stored = self._field_access(producer, field_name)
            case _:
                stored = resolution
        zip_depth = len(resolution_context)
        assert zip_depth <= len(scope.context.cardinality)
        assert zip_depth <= len(cardinality_of(stored.output_type))
        self._spans.setdefault(stored, node.span)
        return self._lift_to_context(stored, zip_depth, scope.context, node.span)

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

    def _cast(self, operand: lqp.LQPNode, conversion: Conversion, span: Span) -> lqp.CastNode:
        """`operand` converted by `conversion`, an implicit cast whose source
        is `span`, the operand as the query writes it at this use. The cast
        keeps the operand's axes, and its element is optional where the
        operand's is."""
        operand_type = operand.output_type
        cast = lqp.CastNode(
            output_type=wrap(
                NqlType(conversion.target, optional=element_of(operand_type).optional),
                cardinality_of(operand_type),
            ),
            operand=operand,
            conversion=conversion,
            cast_if=False,
        )
        self._spans[cast] = span
        return cast

    def _lift_operand(self, producer: lqp.LQPNode, donor: lqp.LQPNode, span: Span) -> lqp.LQPNode:
        """`producer` lifted to `donor` when it is shorter: it is one value per
        row of the context, so it is zipped with all its axes."""
        producer_depth = len(cardinality_of(producer.output_type))
        if producer_depth >= len(cardinality_of(donor.output_type)):
            return producer
        return self._lift(producer, donor, producer_depth, span)

    def _lift(
        self, producer: lqp.LQPNode, donor: lqp.LQPNode, zip_depth: int, span: Span
    ) -> lqp.LiftNode:
        """`producer` zipped with the first `zip_depth` axes of `donor` and
        broadcast over the rest; its source is `span`."""
        producer_type = producer.output_type
        output_cardinality = (
            cardinality_of(donor.output_type) + cardinality_of(producer_type)[zip_depth:]
        )
        lift = lqp.LiftNode(
            # A lift repeats values: the element is optional where the
            # producer's is.
            output_type=wrap(element_of(producer_type), output_cardinality),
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
        against the function's parameters (`bind_arguments`, or for a
        scalar function `bind_scalar_arguments`) before any is visited.
        The function then types the call and builds its node
        (`Function.build`), asking for each argument when it needs it; the
        builder builds it in the scoping its parameter declares.
        """
        # Resolve the function. An operator spelled as a keyword is reached
        # only as an operator: `and(a, b)` calls no function.
        if node.name in ast.KEYWORD_OPERATORS:
            raise AnnotationError(f"unknown function {node.name!r}", node.span)
        match self._functions.function(node.name):
            case None:
                raise AnnotationError(f"unknown function {node.name!r}", node.span)
            case ScalarFunction() as scalar_function:
                bind_scalar_arguments(node, scalar_function)
                return self._scalar_call(scalar_function, tuple(node.args), node.span, scope)
            case ListFunction() as function:
                pass
            case function:
                raise AssertionError(f"{function.name}: an unknown kind of function")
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
                return scope.context.cardinality

            @property
            def type_catalog(self) -> TypeCatalog:
                return builder._type_catalog

            def argument(self, name: str) -> Argument:
                assert parameters[name].scoping is Scoping.VALUE
                argument = arguments[name]
                return Argument(builder.visit(argument, scope), argument.span)

            def cast(
                self, operand: lqp.LQPNode, conversion: Conversion, span: Span
            ) -> lqp.CastNode:
                return builder._cast(operand, conversion, span)

            def positional_arguments(self) -> tuple[Argument, ...]:
                raise AssertionError("a list function asks for its arguments by name")

            def lift(self, producer: lqp.LQPNode, donor: lqp.LQPNode, span: Span) -> lqp.LQPNode:
                raise AssertionError("a list function lifts no argument")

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
                # Applied to each immediate element of `to`: an input frame
                # for the element, then, given `it`, one over `it`, paired
                # with the same rows. `*` expands the last, and the binder
                # names it.
                input_frames = [
                    InputFrame(to),
                    *([] if it is None else [InputFrame(it)]),
                ]
                # The struct's input: the element, or the `it` given.
                input_frame = input_frames[-1]
                bound_name_frame = BoundNameFrame(
                    input_frame.input_lqp, bound_name=bound_name(struct.binder)
                )
                # Once per immediate element of `to`, one axis past the
                # call's context: `to` itself for `group`, whose elements are
                # not lists, and otherwise a donor at that axis (`sort` of a
                # list of lists).
                context = builder._step_context(to, len(scope.context.cardinality) + 1, node.span)
                projection, spans = builder._visit_struct(
                    struct.fields,
                    scope.enter(context, *input_frames, bound_name_frame),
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

    def _filter(
        self, node: ast.Bracket, input_lqp: lqp.LQPNode, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """The bracket `[p]` over `input_lqp`: it filters the immediate
        elements of `input_lqp`, the last axis of `context`, with `p`
        evaluated once per row of `context`."""
        input_type = input_lqp.output_type
        input_cardinality = cardinality_of(input_type)
        depth = len(context.cardinality)

        self._record_binder(node.binder, input_lqp)
        predicate_scope = self._element_scope(input_lqp, scope, context, node.binder)
        predicate = self.visit(node.expr, predicate_scope)
        predicate_type = predicate.output_type
        # The predicate starts with the context's axes; it must be one bool
        # per row of them, not a list per row.
        if len(cardinality_of(predicate_type)) != depth:
            raise AnnotationError(
                "filter predicate has incompatible cardinality: it's a list for each element",
                node.expr.span,
            )
        if element_kind(predicate_type) != BOOL:
            raise AnnotationError("filter predicate must be bool", node.expr.span)
        if element_of(predicate_type).optional:
            raise AnnotationError("filter predicate must be bool, not bool?", node.expr.span)
        # Output cardinality contract is documented on lqp.FilterNode.
        return lqp.FilterNode(
            # The filter keeps the elements as they are, and the filtered list
            # may be null where the input's is.
            output_type=wrap(
                element_of(input_type),
                (
                    *input_cardinality[: depth - 1],
                    Axis(Alignment(Minted.ROWS), optional=input_cardinality[depth - 1].optional),
                    *input_cardinality[depth:],
                ),
            ),
            input=input_lqp,
            predicate=predicate,
        )

    def _visit_pipe(self, node: ast.Pipe, scope: Scope) -> lqp.LQPNode:
        """`x | e` (docs/language/pipe.md). Both sides are visited in the pipe's own
        context, so `x | it` types as `x`. A pipe has no node of its own: the
        bound name (`it` or the binder's) in the body is a direct edge to the
        input's LQP."""
        input_lqp = self.visit(node.input, scope)
        self._record_binder(node.binder, input_lqp)
        bound_name_frame = BoundNameFrame(input_lqp, bound_name=bound_name(node.binder))
        return self.visit(node.body, scope.push(bound_name_frame))

    def _struct_projection(
        self, struct: ast.Struct, input_lqp: lqp.LQPNode, scope: Scope
    ) -> lqp.LQPNode:
        """The step `.{...}`: `struct` applied to `input_lqp`, the source of
        the dot whose body it starts, once per row of the context of `scope`,
        the dot's body."""
        self._record_binder(struct.binder, input_lqp)
        input_frame = InputFrame(input_lqp)
        bound_name_frame = BoundNameFrame(input_lqp, bound_name=bound_name(struct.binder))
        projection, _ = self._visit_struct(struct.fields, scope.push(input_frame, bound_name_frame))
        return projection

    def _value_projection(
        self, node: ast.ValueProjection, input_lqp: lqp.LQPNode, scope: Scope
    ) -> lqp.LQPNode:
        """The step `.(expr)`, typed like one struct projection field (docs/language/projection.md):
        `expr` is visited once per row of the context of `scope`, the body of
        the dot whose source is `input_lqp`, so its type starts with that
        context's cardinality. There is no node to assemble a struct: the
        value per element is its LQP."""
        self._record_binder(node.binder, input_lqp)
        element_scope = self._element_scope(input_lqp, scope, scope.context, node.binder)
        return self.visit(node.expr, element_scope)

    @staticmethod
    def _check_step_input(input_lqp: lqp.LQPNode, context: Context, span: Span) -> None:
        """The input of a step, a dot's source or a filter's operand, built in
        `context`, is one steps support yet: no axis of `context` is
        optional, the input is not optional there (the list along the next
        axis, or the value when there is none), and no list inside its
        immediate elements is optional. Skipping null, and binding `it` to
        each optional inner list (docs/language/optional-values.md), are not supported yet. A
        list that is not optional may have optional elements; the step binds
        each as it is."""
        input_type = input_lqp.output_type
        depth = len(context.cardinality)
        if any(axis.optional for axis in context.cardinality) or is_optional_at(input_type, depth):
            raise UnsupportedError("steps on an optional value are not supported yet", span)
        if any(axis.optional for axis in cardinality_of(input_type)[depth + 1 :]):
            raise UnsupportedError("steps on a list of optional lists are not supported yet", span)

    @staticmethod
    def _element_scope(
        input_lqp: lqp.LQPNode, scope: Scope, context: Context, binder: ast.Binder | None
    ) -> Scope:
        """The scope of a body evaluated once per element of `input_lqp`, per
        row of `context`: a value projection's body or a filter predicate. It
        is `scope` plus an input frame, which resolves the element's fields,
        and a bound-name frame that binds the element to the binder's name,
        `it` without one (docs/language/it-and-binders.md)."""
        return scope.enter(
            context,
            InputFrame(input_lqp),
            BoundNameFrame(input_lqp, bound_name=bound_name(binder)),
        )

    def _record_binder(self, binder: ast.Binder | None, bound: lqp.LQPNode) -> None:
        """Keep the value a written binder names, so that `type_of(binder)`
        gives its type."""
        if binder is not None:
            self._built[id(binder)] = bound

    def _visit_struct(
        self,
        fields: list[ast.Field],
        scope: Scope,
    ) -> tuple[lqp.ProjectionNode, dict[str, Span]]:
        """A struct, of a struct literal, a projection or a function argument:
        one struct per row of the context of `scope`, with a growing output frame in which
        each field sees the fields before it. The caller pushes the frames of
        what the struct is applied to: for a projection, an input frame for
        the element and a `BoundNameFrame` binding it; for a function
        argument, input frames and a `BoundNameFrame`; for a struct literal,
        nothing (docs/implementation/scope.md). `*` expands the fields of the innermost
        bound value, what `it` or the binder names.

        A field's type is its value's type under the context's list levels:
        in context `(K,)`, a field `name: text @ (K,)` has type `text`, and a
        nested field `orders: {...} @ (K, B)` has type `{...} @ (B,)`.

        Returns the struct's projection and, per output field, the span of
        the field that produced it."""
        input_cardinality = scope.context.cardinality
        projection_input = scope.context.input if input_cardinality else None

        output_frame = OutputFrame()
        field_scope = scope.push(output_frame)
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
                    # `*` is `f: it.f` for each field `f` of the bound value.
                    bound_frame = innermost_bound_frame(scope)
                    if bound_frame is None:
                        raise AnnotationError("'*' has nothing to expand", field.span)
                    star_struct = element_kind(bound_frame.input_lqp.output_type)
                    if not isinstance(star_struct, StructType):
                        raise AnnotationError("'*' needs a struct to expand", field.span)
                    for field_def in star_struct.fields:
                        if field_def.name in seen:
                            continue
                        access = self._field_access(bound_frame.input_lqp, field_def.name)
                        self._spans.setdefault(access, field.span)
                        add(field_def.name, access, field.span)
                case ast.NamedField(name=name, expr=expr):
                    if name in seen:
                        raise AnnotationError(f"duplicate field {name!r}", field.span)
                    add(name, self.visit(expr, field_scope), field.span)

        output_type = wrap(
            NqlType(StructType(fields=tuple(out_fields)), optional=False), input_cardinality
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
