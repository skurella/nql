from collections.abc import Callable
from typing import Protocol, assert_never

from nql.catalog import SchemaCatalog
from nql.errors import (
    AnnotationError,
    ExecutionError,
    ReadsDataError,
    ReadsRowError,
    UnsupportedError,
)
from nql.exec.constant import constant_value
from nql.functions import default_catalog as default_function_catalog
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import (
    Argument,
    Call,
    Function,
    ScalarFunction,
)
from nql.functions.signatures import (
    Default,
    Parameter,
    ParameterList,
    PassedBy,
)
from nql.planner import ast, lqp
from nql.planner.arguments import call_parameters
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
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted, same_cardinality
from nql.types.cast import cast_to
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import BOOL, TYPE, FieldDef, PrimitiveType, StructType
from nql.types.syntax import type_syntax
from nql.types.type import (
    NqlType,
    cardinality_of,
    common_type,
    effective_field_type,
    element_kind,
    element_of,
    is_optional_at,
    optional_at,
    outermost_optional_depth,
    present_at,
    relative_field_type,
    same_kind,
    same_type,
    strip,
    struct_element,
    wrap,
)
from nql.values import TypeValue, Value


class ConstantEvaluator(Protocol):
    """Finds the value of a node while the plan around it is being built
    (`nql.exec.constant.constant_value`)."""

    def __call__(
        self, node: lqp.LQPNode, *, context_inputs: frozenset[lqp.LQPNode], depth: int
    ) -> Value: ...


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
    - A field step (`.foo` or `->foo`) always lowers to a FieldAccessNode.
    - A `->` step whose result is a list lowers to a FlattenNode over that
      step's node, which joins the lists of the elements.
    - There is one FieldAccessNode per producer and field, however the
      query reads the field (`_field_access`).
    - A name reference, literal or struct without fields whose value is at
      a shorter context than its own is wrapped in a LiftNode over the
      context's input; a binary operator lifts an operand that is one value
      per row to the other operand, and `group` its output rows when they
      have no fields. No other node lifts.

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
        constant_value: ConstantEvaluator = constant_value,
    ) -> None:
        self._catalog = catalog
        self._constant_value = constant_value
        self._functions = (
            functions if functions is not None else default_function_catalog.FUNCTION_CATALOG
        )
        self._type_catalog = (
            type_catalog if type_catalog is not None else default_catalog.TYPE_CATALOG
        )
        # LQP for every AST node visited so far, keyed by `id(node)`, and for
        # a given function argument (`group`'s `by:`) its struct.
        self._built: dict[int, lqp.LQPNode] = {}
        # Source span for each LQP node: the first AST node that produced
        # it, or for nodes the builder adds itself (lifts, group keys, `*`
        # reads) the source they stand for.
        self._spans = _NodeSpans()
        # The read of each field of each producer built so far: one node per
        # producer and field (`_field_access`). An early optimization, for
        # more concise unoptimized plans; correctness does not need it.
        self._field_accesses: dict[tuple[lqp.LQPNode, str], lqp.FieldAccessNode] = {}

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
            case ast.Each():
                result = self._visit_each(node, scope)
            case ast.Bracket():
                result = self._visit_bracket(node, scope)
            case ast.FieldAccess():
                result = self._visit_field_access(node, self._dot_source(scope))
            case ast.StructProjection():
                source = self._dot_source(scope)
                result = self._struct_projection(node, source, scope, scope.context)
            case ast.ValueProjection():
                source = self._dot_source(scope)
                result = self._value_projection(node, source, scope, scope.context)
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
            case ast.Cast():
                result = self._visit_cast(node, scope)
            case _:
                assert_never(node)
        return self._record(node, result)

    def _record(self, node: ast.Expression, result: lqp.LQPNode) -> lqp.LQPNode:
        """Record `result` as the LQP of `node`. First span wins: a node
        shared by a wrapper (a pipe returns its body's LQP) keeps the inner
        span, and a sibling ref keeps its definition's."""
        self._spans.setdefault(result, self._own_span(node))
        self._built[id(node)] = result
        return result

    @staticmethod
    def _own_span(node: ast.Expression) -> Span:
        """The query text of `node` itself: a bracket or projection step is its
        own `[...]`, `.{...}` or `.(...)`, not its input. That of a path
        `xs->step` is the step's: `->{...}` in `xs->{...}`."""
        match node:
            case ast.Each(step=step):
                return Builder._own_span(step)
            case (
                ast.Bracket(suffix_span=span)
                | ast.StructProjection(suffix_span=span)
                | ast.ValueProjection(suffix_span=span)
            ):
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
        # The body's rows: the source's elements, its first axis past `K`
        # when it is a list there; when they are lists too, so are their fields.
        body_context = Context(source, context_depth + 1 if is_list else context_depth)
        dot_frame = BoundNameFrame(source)
        return self.visit(node.body, scope.enter(body_context, dot_frame))

    def _visit_each(self, node: ast.Each, scope: Scope) -> lqp.LQPNode:
        """`source->step` (docs/language/steps.md): `source` is a list in each row
        of the context `K`, and the step is applied to each element, one axis
        past `K`. The results go into one list per row of `K`: where the
        step gives a list, the lists of its elements are joined."""
        source = self.visit(node.source, scope)
        context_depth = len(scope.context.cardinality)
        if len(cardinality_of(source.output_type)) <= context_depth:
            raise AnnotationError(
                "'->' requires a list, but what it follows is a single value", node.source.span
            )

        elements_context = Context(source, context_depth + 1)
        result = self._step(node.step, source, scope, elements_context)

        # One result per element: they are the list.
        if len(cardinality_of(result.output_type)) == elements_context.depth:
            return result

        # A list per element: join the elements' axis and the next one.
        joined_axis = Axis(
            Alignment(Minted.ROWS), optional=is_optional_at(result.output_type, context_depth)
        )
        return lqp.FlattenNode(
            output_type=wrap(
                strip(result.output_type, context_depth + 2),
                (*scope.context.cardinality, joined_axis),
            ),
            input=result,
        )

    def _step(
        self, step: ast.Step, source: lqp.LQPNode, scope: Scope, context: Context
    ) -> lqp.LQPNode:
        """The step of a `->`, written in `scope` and applied to each element of
        `source`: its value once per row of `context`, those elements. A dot's
        step is built by `visit`, in the scope the dot makes for it."""
        match step:
            case ast.FieldAccess():
                # A list of structs has no fields itself, though each struct does.
                if len(cardinality_of(source.output_type)) > context.depth:
                    raise AnnotationError("cannot access field on non-struct type", step.span)
                result = self._visit_field_access(step, source)
            case ast.StructProjection():
                result = self._struct_projection(step, source, scope, context)
            case ast.ValueProjection():
                result = self._value_projection(step, source, scope, context)
            case _:
                assert_never(step)
        return self._record(step, result)

    def _visit_bracket(self, node: ast.Bracket, scope: Scope) -> lqp.LQPNode:
        """`operand[p]` filters `operand`, which must be a list in each row
        of the context `K`: `p` is evaluated once per element, one axis past
        `K`. In a dot's body the operand is what the step on its left gives,
        so `xs.f[p]` is `xs.(f[p])`."""
        operand = self.visit(node.operand, scope)
        context_depth = len(scope.context.cardinality)

        # The operand must be a list in each row of `K`.
        if len(cardinality_of(operand.output_type)) <= context_depth:
            raise AnnotationError(
                "filter requires a list, but what it follows is a single value", node.operand.span
            )

        # Build the predicate once per element.
        predicate_context = Context(operand, context_depth + 1)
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

    def _visit_field_access(self, node: ast.FieldAccess, obj: lqp.LQPNode) -> lqp.LQPNode:
        """The step `.name` or `->name` applied to `obj`."""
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
        `.f`, `->f`, `*`)."""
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
        return self._call(function, (node.left, node.right), (), scope, node.span)

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope) -> lqp.LQPNode:
        """`op operand`: a call of the scalar function the catalog has for
        the symbol, with one argument."""
        function = self._operator(node.op, 1, node.span)
        return self._call(function, (node.operand,), (), scope, node.span)

    def _operator(self, symbol: str, arity: int, span: Span) -> ScalarFunction:
        """The scalar function the catalog has for an operator's symbol or
        keyword, with a signature for `arity` operands (`-` has both)."""
        kind = "unary operator" if arity == 1 else "operator"
        match self._functions.function(symbol):
            case ScalarFunction() as function:
                pass
            case _:
                raise AnnotationError(f"unknown {kind} {symbol!r}", span)
        if not any(len(signature.parameters) == arity for signature in function.signatures):
            raise AnnotationError(f"unknown {kind} {symbol!r}", span)
        return function

    def _visit_coalesce(self, node: ast.Coalesce, scope: Scope) -> lqp.LQPNode:
        """`x ?? fallback` (docs/language/resolving-optional-values.md): it
        resolves the outermost `?` of `x` going inward from the context `K`,
        the value per row of `K` or, on a list that is not optional, the
        first optional level inside it. The fallback is one value per row of
        `K`, lifted to each value resolved, and has the element type of `x`,
        or one side's element converts to the other's by a conversion
        declared implicit, and that side is cast. The result is optional
        where the fallback is."""
        value = self.visit(node.value, scope)
        fallback = self.visit(node.fallback, scope)
        value_type = value.output_type
        fallback_type = fallback.output_type
        depth = len(scope.context.cardinality)

        # The level resolved: the outermost optional one from `K` inward.
        resolved_depth = outermost_optional_depth(value_type, depth)
        if resolved_depth is None:
            raise AnnotationError("'??' needs an optional value on its left", node.value.span)

        mismatch = AnnotationError(
            "'??' fallback must have the type of the optional value on its left",
            node.fallback.span,
        )
        value_is_one_per_row = len(cardinality_of(value_type)) == depth
        resolved_is_list = len(cardinality_of(value_type)) > resolved_depth
        fallback_is_list = len(cardinality_of(fallback_type)) > depth

        # A list fallback never matches one value per row; with a list value,
        # or for a list's elements, the result would need a fresh alignment
        # or a pairing, not implemented yet.
        if fallback_is_list:
            if value_is_one_per_row:
                raise mismatch
            raise UnsupportedError("'??' on lists is not supported yet", node.span)

        # A value resolved that is a list never matches one value.
        if resolved_is_list:
            raise mismatch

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

        # The fallback, one value per row of `K`, lifted to each value resolved.
        fallback = self._lift_operand(fallback, value, node.fallback.span)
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
        """`x!`: `x` with its outermost `?` going inward from the context `K`
        made present: the value per row of `K` or, on a list that is not
        optional, the first optional level inside it."""
        operand = self.visit(node.operand, scope)
        resolved_depth = outermost_optional_depth(
            operand.output_type, len(scope.context.cardinality)
        )
        if resolved_depth is None:
            raise AnnotationError("'!' needs an optional value", node.operand.span)
        return self._cast_present(operand, resolved_depth, node.span)

    def _visit_cast(self, node: ast.Cast, scope: Scope) -> lqp.LQPNode:
        """`x::T` and `x::?T`: the value of `x` per row of the context `K`,
        cast as a whole to the type `T` gives. Under `::?` the output is
        optional, since a value that does not cast gives null."""
        operand = self.visit(node.operand, scope)
        to = self._cast_target(node.target, scope)

        # The cast of the value per row of `K`.
        depth = len(scope.context.cardinality)
        value_type = strip(operand.output_type, depth)
        if (value_cast := cast_to(value_type, to, self._type_catalog)) is None:
            raise AnnotationError(
                f"no conversion from {type_syntax(value_type)} to {to}", node.span
            )
        output_type, conversion = value_cast
        if node.cast_if:
            output_type = optional_at(output_type, 0)

        return lqp.CastNode(
            output_type=wrap(output_type, cardinality_of(operand.output_type)[:depth]),
            operand=operand,
            conversion=conversion,
            cast_if=node.cast_if,
            depth=depth,
        )

    def _cast_target(self, node: ast.Expression, scope: Scope) -> TypeValue:
        """The type that `T` of `x::T` gives. `T` is any expression that gives
        a type, the same in every row of the context `K`."""
        type_lqp = self.visit(node, scope)
        context = scope.context.cardinality
        if not same_type(type_lqp.output_type, wrap(NqlType(TYPE, optional=False), context)):
            raise AnnotationError("the cast's target is not a type", node.span)

        try:
            value = self._constant_value(
                type_lqp, context_inputs=scope.context_inputs, depth=len(context)
            )
        except ReadsRowError as error:
            raise AnnotationError("the cast's target depends on its row", node.span) from error
        except ReadsDataError as error:
            raise AnnotationError("the cast's target reads data", node.span) from error
        except ExecutionError as error:
            raise AnnotationError(str(error), node.span) from error
        assert isinstance(value, TypeValue)
        return value

    def _visit_struct_literal(self, node: ast.Struct, scope: Scope) -> lqp.LQPNode:
        """A struct literal is one struct per row of its context K (`()`
        outside any). It binds nothing: `it` and every other name in it
        resolve as around it, and `*` expands the fields of the value bound
        around it."""
        if node.binder is not None:
            raise AnnotationError("a struct literal takes no binder", node.binder.span)
        struct, _ = self._visit_struct(node.fields, scope, node.span)
        return struct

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
        return self._lift(stored, context.input, zip_depth, context.depth, span)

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
            depth=len(cardinality_of(operand_type)),
        )
        self._spans[cast] = span
        return cast

    def _cast_present(self, operand: lqp.LQPNode, depth: int, span: Span) -> lqp.CastNode:
        """`operand` with the value `depth` levels in made present, which `x!`
        is: a cast without a conversion, whose source is `span`."""
        cast = lqp.CastNode(
            output_type=present_at(operand.output_type, depth),
            operand=operand,
            conversion=None,
            cast_if=False,
            depth=depth,
        )
        self._spans[cast] = span
        return cast

    def _lift_operand(self, producer: lqp.LQPNode, donor: lqp.LQPNode, span: Span) -> lqp.LQPNode:
        """`producer` lifted to `donor` when it is shorter: it is one value per
        row of the context, so it is zipped with all its axes."""
        producer_depth = len(cardinality_of(producer.output_type))
        donor_depth = len(cardinality_of(donor.output_type))
        if producer_depth >= donor_depth:
            return producer
        return self._lift(producer, donor, producer_depth, donor_depth, span)

    def _lift(
        self, producer: lqp.LQPNode, donor: lqp.LQPNode, zip_depth: int, depth: int, span: Span
    ) -> lqp.LiftNode:
        """`producer` zipped with the first `zip_depth` axes of `donor` and
        broadcast over the rest of its first `depth`; its source is `span`."""
        producer_type = producer.output_type
        output_cardinality = (
            cardinality_of(donor.output_type)[:depth] + cardinality_of(producer_type)[zip_depth:]
        )
        lift = lqp.LiftNode(
            # A lift repeats values: the element is optional where the
            # producer's is.
            output_type=wrap(element_of(producer_type), output_cardinality),
            producer=producer,
            donor=donor,
            zip_depth=zip_depth,
            depth=depth,
        )
        self._spans[lift] = span
        return lift

    def _visit_call(self, node: ast.Call, scope: Scope) -> lqp.LQPNode:
        """A call resolves its name before its arguments, so the first unknown
        function in source order is reported. An operator spelled as a
        keyword is reached only as an operator: `and(a, b)` calls no
        function."""
        if node.name in ast.KEYWORD_OPERATORS:
            raise AnnotationError(f"unknown function {node.name!r}", node.span)
        function = self._functions.function(node.name)
        if function is None:
            raise AnnotationError(f"unknown function {node.name!r}", node.span)
        return self._call(function, tuple(node.args), tuple(node.named_args), scope, node.span)

    def _call(
        self,
        function: Function,
        positional: tuple[ast.Expression, ...],
        named: tuple[ast.NamedArgument, ...],
        scope: Scope,
        span: Span,
    ) -> lqp.LQPNode:
        """A call of any function, an operator included. The arguments are
        checked against the function's parameters (`call_parameters`) before
        any is visited. The function then types the call and builds its node
        (`Function.build`), asking for each argument when it needs it, built
        in the call's scope or applied to each element of a list, as it asks.
        """
        parameters = call_parameters(function, len(positional), named, span)
        call = self._BuilderCall(self, parameters, positional, named, scope, span)
        result = function.build(call)

        # Every argument the call gives is built, so its errors are reported
        # and it has a type to show.
        argument_expressions = (*positional, *(argument.expr for argument in named))
        assert all(id(expression) in self._built for expression in argument_expressions)
        return result

    class _BuilderCall(Call):
        """A call of a function as the LQP builder builds it. It gives each of
        `parameters` its argument, built in `scope` when the function asks for
        it; `span` is the call's."""

        def __init__(
            self,
            builder: "Builder",
            parameters: ParameterList,
            positional: tuple[ast.Expression, ...],
            named: tuple[ast.NamedArgument, ...],
            scope: Scope,
            span: Span,
        ) -> None:
            self._builder = builder
            self._parameters = parameters
            # The argument the call gives for each parameter, by name.
            positional_parameter_names = [
                p.name for p in parameters if p.passed_by is PassedBy.POSITION
            ]
            self._given: dict[str, ast.Expression] = {
                **dict(zip(positional_parameter_names, positional, strict=True)),
                **{argument.name: argument.expr for argument in named},
            }
            self._span = span
            self._scope = scope
            # Per argument applied so far, the span of the field that produced
            # each output field.
            self._function_spans: dict[str, dict[str, Span]] = {}

        @property
        def span(self) -> Span:
            return self._span

        @property
        def parameter_names(self) -> tuple[str, ...]:
            return tuple(parameter.name for parameter in self._parameters)

        @property
        def context(self) -> Cardinality:
            return self._scope.context.cardinality

        @property
        def type_catalog(self) -> TypeCatalog:
            return self._builder._type_catalog

        def _parameter(self, name: str) -> Parameter[PrimitiveType | None]:
            """The parameter the call binds that is called `name`."""
            parameter = next((p for p in self._parameters if p.name == name), None)
            assert parameter is not None, f"the call binds no parameter {name!r}"
            return parameter

        def uses_default_argument(self, name: str) -> bool:
            self._parameter(name)
            return name not in self._given

        def argument(self, name: str) -> Argument:
            expression = self._given[name]
            return Argument(self._builder.visit(expression, self._scope), expression.span)

        def cast(self, operand: lqp.LQPNode, conversion: Conversion, span: Span) -> lqp.CastNode:
            return self._builder._cast(operand, conversion, span)

        def lift(self, producer: lqp.LQPNode, donor: lqp.LQPNode, span: Span) -> lqp.LQPNode:
            return self._builder._lift_operand(producer, donor, span)

        def apply_argument(
            self,
            name: str,
            to: lqp.LQPNode,
            *,
            it: lqp.LQPNode | None = None,
        ) -> lqp.LQPNode:
            # The struct the call gives, or else the default `{*}`.
            parameter = self._parameter(name)
            uses_default = self.uses_default_argument(name)
            if uses_default:
                assert parameter.default is Default.ALL_FIELDS, (
                    f"parameter {name!r} left out has no default `{{*}}`"
                )
                struct = ast.Struct(span=self._span, fields=[ast.Star(span=self._span)])
            else:
                struct = self._given[name]
                if not isinstance(struct, ast.Struct):
                    raise AnnotationError(
                        f"'{name}:' must be a struct, e.g. {name}: {parameter.example}",
                        struct.span,
                    )
            # Applied to each element of `to`, in the context of `to`: a
            # input frame for the element, then, given `it`, one over
            # `it`, paired with the same rows. `*` expands the last, and
            # the binder names it.
            input_frames = [
                InputFrame(to),
                *([] if it is None else [InputFrame(it)]),
            ]
            # The struct's input: the element, or the `it` given.
            input_frame = input_frames[-1]
            bound_name_frame = BoundNameFrame(
                input_frame.input_lqp, bound_name=bound_name(struct.binder)
            )
            struct_lqp, spans = self._builder._visit_struct(
                struct.fields,
                self._scope.enter(
                    Context(to, len(cardinality_of(to.output_type))),
                    *input_frames,
                    bound_name_frame,
                ),
                struct.span,
            )
            assert same_cardinality(
                cardinality_of(struct_lqp.output_type), cardinality_of(to.output_type)
            ), "a function argument's struct is not one per element of what it is applied to"
            if it is not None:
                # `it` spans its first read and, when the struct does not
                # read it, the struct.
                self._builder._spans.setdefault(it, struct.span)
            if not uses_default:
                # A given argument has a type to show. A default is built
                # from an AST that lives only during this call, so its
                # `id` is not kept.
                self._builder._built[id(struct)] = struct_lqp
                self._builder._record_binder(struct.binder, input_frame.input_lqp)
            self._function_spans[name] = spans
            return struct_lqp

        def set_span(self, node: lqp.LQPNode, span: Span) -> None:
            self._builder._spans[node] = span

        def function_span(self, name: str, field: str) -> Span:
            return self._function_spans[name][field]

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
        self,
        node: ast.StructProjection,
        input_lqp: lqp.LQPNode,
        scope: Scope,
        context: Context,
    ) -> lqp.ProjectionNode:
        """The step `.{b => fields}`, which is `.(b => {fields})`: the struct is
        built once per row of `context`, the rows of `input_lqp` or of its
        elements."""
        struct = node.struct

        def build_struct(element_scope: Scope) -> lqp.LQPNode:
            struct_lqp, _ = self._visit_struct(struct.fields, element_scope, struct.span)
            return struct_lqp

        return self._projection(
            input_lqp, scope, context, struct.binder, build_struct, self._own_span(node)
        )

    def _value_projection(
        self,
        node: ast.ValueProjection,
        input_lqp: lqp.LQPNode,
        scope: Scope,
        context: Context,
    ) -> lqp.ProjectionNode:
        """The step `.(b => expr)`, typed like one struct projection field
        (docs/language/projection.md): `expr` is built once per row of
        `context`, the rows of `input_lqp` or of its elements."""

        def build_value(element_scope: Scope) -> lqp.LQPNode:
            return self.visit(node.expr, element_scope)

        return self._projection(
            input_lqp, scope, context, node.binder, build_value, self._own_span(node)
        )

    def _projection(
        self,
        input_lqp: lqp.LQPNode,
        scope: Scope,
        context: Context,
        binder: ast.Binder | None,
        build_value: Callable[[Scope], lqp.LQPNode],
        span: Span,
    ) -> lqp.ProjectionNode:
        """A projection step written in `scope` and applied to `input_lqp`: its
        value is built by `build_value` once per row of `context`, the rows of
        `input_lqp` or of its elements, with the element's fields in scope and
        the element bound to `binder`, or `it` without one."""
        assert context.input is input_lqp, "a step's rows are not those of its input"
        # Where the element may be null, one optional value per row or a
        # list's optional element, the step skips null: the value is built
        # over `input_lqp!`, spanned at the step's own text `span`, and the
        # step gives null where `input_lqp` is.
        skips_null = is_optional_at(input_lqp.output_type, context.depth)
        element = input_lqp
        if skips_null:
            element = self._cast_present(input_lqp, context.depth, span)
        self._record_binder(binder, element)
        value = build_value(self._element_scope(element, scope, context, binder))
        output_type = value.output_type
        if skips_null:
            output_type = optional_at(output_type, context.depth)
        return lqp.ProjectionNode(
            output_type=output_type, input=input_lqp, value=value, depth=context.depth
        )

    @staticmethod
    def _element_scope(
        input_lqp: lqp.LQPNode, scope: Scope, context: Context, binder: ast.Binder | None
    ) -> Scope:
        """The scope of a body evaluated once per element of `input_lqp`, per
        row of `context`: a projection step's value or a filter predicate. It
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
        span: Span,
    ) -> tuple[lqp.LQPNode, dict[str, Span]]:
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

        A struct without fields is one `{}`, lifted to the context as a
        literal is. The struct and its lift come from `span`, the struct's.

        Returns the struct's LQP and, per output field, the span of the field
        that produced it."""
        input_cardinality = scope.context.cardinality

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

        struct_type = NqlType(StructType(fields=tuple(out_fields)), optional=False)

        # A struct without fields has nothing to give its rows.
        if not output_frame.entries:
            empty_struct = lqp.StructNode.empty()
            self._spans.setdefault(empty_struct, span)
            return self._lift_to_context(empty_struct, 0, scope.context, span), spans

        struct = lqp.StructNode(
            output_type=wrap(struct_type, input_cardinality), fields=tuple(output_frame.entries)
        )
        self._spans.setdefault(struct, span)
        return struct, spans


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
