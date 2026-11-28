from collections.abc import Callable
from functools import partial
from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, UnsupportedError, singleton_message
from nql.functions.catalog import FunctionCatalog, builtin_functions
from nql.functions.declarations import Call, Parameter, Scoping
from nql.planner import ast, lqp
from nql.planner.arguments import bind_arguments
from nql.planner.lqp.optional import skipping_null
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.planner.scope import (
    BoundNameFrame,
    InputFrame,
    SchemaFrame,
    Scope,
    StructFrame,
    bound_name,
    context_cardinality,
    context_input,
    innermost_bound_name,
    resolve,
)
from nql.span import Span
from nql.types import (
    BoolType,
    DynamicType,
    ElementType,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
    cast_output_type,
    effective_field_type,
    optional_at,
    relative_field_type,
    same_element,
    same_shape,
    with_optional_at,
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
        # AST nodes the builder made itself (`_keep`).
        self._made: list[ast.Node] = []

    def build(
        self,
        node: ast.Expression,
        root: lqp.LQPNode | None = None,
        root_names: tuple[str, ...] = (ast.IT,),
    ) -> lqp.LQPNode:
        """The LQP of the query `node`. Given a `root`, each of `root_names`
        names it. When the root is one value, the query is applied to it as
        a projection's body is to its element, so its fields are in scope (a
        dynamic root's through the fallback to a dynamic element); a list
        root's elements' fields are not, or the whole query would be
        evaluated once per element."""
        scope: Scope = [SchemaFrame(self._catalog)]
        if root is not None:
            if not root.output_type.cardinality:
                scope.append(InputFrame(root))
            scope += [BoundNameFrame(root, bound_name=name) for name in root_names]
        return self.visit(node, scope)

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
            case ast.Path():
                result = self._visit_path(node, scope)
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
        literal = lqp.LiteralNode(
            output_type=NqlType(element_type, optional=False), value=node.value
        )
        self._spans.setdefault(literal, node.span)
        return self._lift_to_context(literal, 0, scope, node.span)

    def _visit_path(self, node: ast.Path, scope: Scope) -> lqp.LQPNode:
        """A path (docs/scope.md): each step is applied to each element of
        the path before it, in the path's own scope, so a step does not see
        the names of an earlier step's element. `path_lqp` is the LQP of the
        path so far, and the next step is evaluated once per row of its
        cardinality up to `depth`."""
        context = len(context_cardinality(scope))
        path_lqp = self.visit(node.start, scope)
        steps: list[ast.Step] = list(node.steps)
        # A bare name read from a dynamic element (the name fallback) is a
        # field read of that element: `t.(e)` is `it.t.(e)`, and is
        # distributed like it.
        if _binds_later(steps, 0) and _reads_through_fallback(node.start, scope):
            match self._fallback_read(path_lqp, scope):
                case (element, name):
                    path_lqp = element
                    steps.insert(0, self._keep(ast.FieldAccess(span=node.start.span, name=name)))
                case None:
                    pass
        # The first step acts on the start's immediate elements, one axis past
        # the context, or on the start itself when it is a single value in
        # each row of the context.
        axes = len(path_lqp.output_type.cardinality)
        depth = context + 1 if axes > context else context
        before = node.start.span
        for index, original_step in enumerate(steps):
            # A field read on a dynamic value, followed by a step that binds
            # elements, applies inside the value: the rest of the path is
            # one step's body (`_distributed_step`).
            step = original_step
            distributed = self._distributes(node, steps, index, path_lqp)
            if distributed:
                step = self._distributed_step(node, steps, index, walks_list=depth > context)
            assert id(step) not in self._built, "AST node built twice"

            match step:
                case ast.Bracket() if depth <= context and not isinstance(
                    path_lqp.output_type.element, DynamicType
                ):
                    # A bracket filters the list the path is walking: it needs
                    # one in each row of the path's context.
                    raise AnnotationError(
                        singleton_message("filter", context_cardinality(scope)), before
                    )
                case _:
                    pass

            # Build the step. Field access skips null itself; a step that binds
            # the path's elements skips null around it.
            match step:
                case ast.FieldAccess():
                    path_lqp = self._field_access(step, path_lqp)
                case ast.StructProjection() | ast.ValueProjection() | ast.Bracket():
                    # The step skips null on the list it walks, or on the
                    # single value it binds when it walks none.
                    walked = depth - 1 if depth > context else context
                    walks_list = depth > context
                    path_lqp = self._skipping_null(
                        path_lqp,
                        walked,
                        before,
                        partial(self._step, step, depth, walks_list, before, scope),
                    )
            self._record(step, path_lqp)
            before = step.span
            if distributed:
                # The path's last step, built inside, shows the path's type.
                self._built[id(node.steps[-1])] = path_lqp
                break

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

    @staticmethod
    def _distributes(
        node: ast.Path, steps: list[ast.Step], index: int, path_lqp: lqp.LQPNode
    ) -> bool:
        """Whether step `index` of `steps`, the steps of the path `node`,
        applied to `path_lqp`, starts a distributed step
        (`_distributed_step`): it reads a field of a dynamic value, and a
        step that binds elements follows. A path that starts at a
        distributed step's leaf, never an array, reads its first field
        directly."""
        if not isinstance(steps[index], ast.FieldAccess):
            return False
        if not isinstance(path_lqp.output_type.element, DynamicType):
            return False
        match node.start:
            case ast.NameRef(name=name) if index == 0 and name.startswith(_LEAF):
                return False
            case _:
                pass
        return _binds_later(steps, index + 1)

    def _distributed_step(
        self, node: ast.Path, steps: list[ast.Step], index: int, *, walks_list: bool
    ) -> ast.ValueProjection:
        """Steps `index` onwards of the path `node`, on a dynamic value, as
        one value projection over the value's leaves: `d.f.(e)` is built as
        `d.($l => $l.f.(e))`, where `$l` is each value in `d` that is not an
        array, through every array level (`_LeavesProjection`). So a step
        after a field read binds the elements of each field value, as on a
        typed path (`customers.orders.(e)` binds one order), and not the
        elements of the arrays the read went through (docs/2026-11-28
        semi-structured.md). When the path walks a list of dynamic values,
        the leaves are taken per element: `d.($w => $w.($l => ...))`."""
        first = steps[index]
        leaf = ast.Binder(span=first.span, name=f"{_LEAF}{index}")
        body = ast.Path(
            span=node.span,
            start=ast.NameRef(span=first.span, name=leaf.name),
            steps=steps[index:],
        )
        projection: ast.ValueProjection = _LeavesProjection(span=node.span, expr=body, binder=leaf)
        if walks_list:
            element = ast.Binder(span=first.span, name=f"{_ELEMENT}{index}")
            walk = ast.Path(
                span=node.span,
                start=ast.NameRef(span=first.span, name=element.name),
                steps=[projection],
            )
            projection = ast.ValueProjection(span=node.span, expr=walk, binder=element)
        return self._keep(projection)

    def _keep[N: ast.Node](self, node: N) -> N:
        """`node`, an AST node the builder made, kept for the builder's
        lifetime: the builder keys what it built by `id`, which a freed node
        would hand on to a new one."""
        self._made.append(node)
        return node

    @staticmethod
    def _fallback_read(path_lqp: lqp.LQPNode, scope: Scope) -> tuple[lqp.LQPNode, str] | None:
        """For `path_lqp`, a name read through the fallback to a dynamic
        element (possibly lifted), the element at the same place and the
        name; None for any other value."""
        read = path_lqp.producer if isinstance(path_lqp, lqp.LiftNode) else path_lqp
        if not isinstance(read, lqp.DynamicFieldAccessNode):
            return None
        fallback_reads = (
            access
            for frame in scope
            if isinstance(frame, InputFrame)
            for access in frame.field_accesses.values()
        )
        if not any(access is read for access in fallback_reads):
            return None
        match path_lqp:
            case lqp.LiftNode(donor=donor, zip_depth=zip_depth):
                element = lqp.LiftNode(
                    output_type=NqlType(
                        read.producer.output_type.element,
                        path_lqp.output_type.cardinality,
                        optional=read.producer.output_type.optional,
                    ),
                    producer=read.producer,
                    donor=donor,
                    zip_depth=zip_depth,
                )
                return element, read.field_name
            case _:
                return read.producer, read.field_name

    def _step(
        self,
        step: ast.StructProjection | ast.ValueProjection | ast.Bracket,
        depth: int,
        walks_list: bool,
        span: Span,
        scope: Scope,
        path_lqp: lqp.LQPNode,
    ) -> lqp.LQPNode:
        """A step that binds the elements of `path_lqp`, evaluated once per
        row of its cardinality up to `depth`; `span` is the path before it.
        When it walks no list (`walks_list`) and binds a dynamic value, the
        step walks the value's elements instead (`_dynamic_step`)."""
        if not walks_list and isinstance(path_lqp.output_type.element, DynamicType):
            leaves = isinstance(step, _LeavesProjection)
            return self._dynamic_step(step, span, scope, path_lqp, leaves=leaves)
        input_frame = InputFrame(path_lqp, donor=self._step_donor(path_lqp, depth, span))
        return self._bound_step(step, input_frame, scope)

    def _bound_step(
        self,
        step: ast.StructProjection | ast.ValueProjection | ast.Bracket,
        input_frame: InputFrame,
        scope: Scope,
    ) -> lqp.LQPNode:
        """The step applied once per row of `input_frame`."""
        match step:
            case ast.StructProjection(struct=struct):
                return self._struct_projection(struct, input_frame, scope)
            case ast.ValueProjection():
                return self._value_projection(step, input_frame, scope)
            case ast.Bracket():
                return self._filter(step, input_frame, scope)

    def _dynamic_step(
        self,
        step: ast.StructProjection | ast.ValueProjection | ast.Bracket,
        span: Span,
        scope: Scope,
        path_lqp: lqp.LQPNode,
        *,
        leaves: bool,
    ) -> lqp.LQPNode:
        """A step on `path_lqp`, one present dynamic value per row of its
        cardinality (docs/2026-11-28 semi-structured.md): the step is applied
        to each element of an array, or once to any other value, and its
        result is one dynamic value per row again. With `leaves`, a value
        projection is applied to every value that is not an array, through
        every array level, and the result keeps the arrays around them. The elements get an axis
        of their own, so the step's body is built like any other; names from
        enclosing frames are lifted over it."""
        cardinality = path_lqp.output_type.cardinality
        elements = lqp.DynamicElementsNode(
            output_type=NqlType(
                DynamicType(),
                (*cardinality, Axis(Alignment(Minted.ELEMENTS), optional=False)),
                optional=True,
            ),
            input=path_lqp,
            leaves=leaves,
        )
        self._spans.setdefault(elements, span)
        result = self._bound_step(step, InputFrame(elements), scope)
        return lqp.DynamicCollectNode(
            output_type=NqlType(DynamicType(), cardinality, optional=True),
            value=result,
            shape=path_lqp,
            leaves=leaves,
        )

    def _step_donor(self, path_lqp: lqp.LQPNode, depth: int, span: Span) -> lqp.LQPNode | None:
        """The donor of a step over `path_lqp`, written at `span` and evaluated
        once per row of `path_lqp`'s cardinality up to `depth`: a projection
        without fields at that cardinality, one `{}` per row, so each field of
        the element is a list. None when that is all of `path_lqp`'s
        cardinality: the step's rows are its input's."""
        cardinality = path_lqp.output_type.cardinality
        if depth == len(cardinality):
            return None
        donor = lqp.ProjectionNode(
            output_type=NqlType(StructType(fields=()), cardinality[:depth], optional=False),
            fields=(),
            input=path_lqp,
        )
        self._spans.setdefault(donor, span)
        return donor

    def _field_access(self, node: ast.FieldAccess, obj: lqp.LQPNode) -> lqp.LQPNode:
        """The step `.name` applied to `obj`."""
        obj_type = obj.output_type
        if isinstance(obj_type.element, DynamicType):
            return lqp.DynamicFieldAccessNode(
                output_type=NqlType(DynamicType(), obj_type.cardinality, optional=True),
                producer=obj,
                field_name=node.name,
            )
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
        right = self.visit(node.right, scope)
        left_type = left.output_type
        right_type = right.output_type
        operator = self._functions.binary_operator(node.op)
        element_type = operator.resolve(left_type.element, right_type.element)
        if element_type is None:
            if DynamicType() in (left_type.element, right_type.element):
                raise AnnotationError(
                    f"operator '{node.op}' takes no dynamic operand; cast it first", node.span
                )
            raise AnnotationError(f"operator '{node.op}' not supported for these types", node.span)
        context = context_cardinality(scope)
        assert same_cardinality(left_type.cardinality[: len(context)], context)
        assert same_cardinality(right_type.cardinality[: len(context)], context)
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

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope) -> lqp.LQPNode:
        operand = self.visit(node.operand, scope)
        operand_type = operand.output_type
        operator = self._functions.unary_operator(node.op)
        element_type = operator.resolve(operand_type.element)
        if element_type is None:
            if isinstance(operand_type.element, DynamicType):
                raise AnnotationError(
                    f"unary '{node.op}' takes no dynamic operand; cast it first", node.span
                )
            raise AnnotationError(f"unary '{node.op}' not supported for this type", node.span)
        return lqp.UnaryExprNode(
            output_type=NqlType(
                element_type, operand_type.cardinality, optional=operand_type.optional
            ),
            op=operator,
            operand=operand,
        )

    def _visit_coalesce(self, node: ast.Coalesce, scope: Scope) -> lqp.LQPNode:
        """`x ?? fallback` (docs/types.md): per row of the context `K`, `x`
        is optional, and the fallback has `x`'s element type or the other of
        int and float. The result is optional where the fallback is."""
        value = self.visit(node.value, scope)
        fallback = self.visit(node.fallback, scope)
        value_type = value.output_type
        fallback_type = fallback.output_type
        depth = len(context_cardinality(scope))
        if not optional_at(value_type, depth):
            raise AnnotationError("'??' needs an optional value on its left", node.value.span)
        mismatch = AnnotationError(
            "'??' fallback must have the type of the value on its left", node.fallback.span
        )
        value_is_list = len(value_type.cardinality) > depth
        fallback_is_list = len(fallback_type.cardinality) > depth
        if value_is_list != fallback_is_list:
            raise mismatch
        if value_is_list:
            # Lists that could only differ in their alignments are not
            # supported yet; any other difference is a type error.
            value_flags = [axis.optional for axis in value_type.cardinality[depth + 1 :]]
            fallback_flags = [axis.optional for axis in fallback_type.cardinality[depth + 1 :]]
            match value_type.element, fallback_type.element:
                case (IntType(), FloatType()) | (FloatType(), IntType()):
                    same_elements = True
                case value_element, fallback_element:
                    same_elements = same_shape(value_element, fallback_element)
            if (
                not same_elements
                or value_flags != fallback_flags
                or value_type.optional != fallback_type.optional
            ):
                raise mismatch
            raise UnsupportedError("'??' on lists is not supported yet", node.span)
        match value_type.element, fallback_type.element:
            case (IntType(), FloatType()) | (FloatType(), IntType()):
                element: ElementType = FloatType()
            case value_element, fallback_element if same_element(value_element, fallback_element):
                element = value_element
            case value_element, fallback_element if same_shape(value_element, fallback_element):
                # The same apart from the alignments of list fields: the
                # result's would be minted, as for lists.
                raise UnsupportedError(
                    "'??' on structs with list fields of different alignments is not supported yet",
                    node.span,
                )
            case _:
                raise mismatch
        return lqp.CoalesceNode(
            output_type=NqlType(element, value_type.cardinality, optional=fallback_type.optional),
            value=value,
            fallback=fallback,
            to_float=not same_element(element, value_type.element)
            or not same_element(element, fallback_type.element),
        )

    def _visit_assert_present(self, node: ast.AssertPresent, scope: Scope) -> lqp.LQPNode:
        """`x!`: `x`, optional per row of the context `K`, made present
        there."""
        operand = self.visit(node.operand, scope)
        depth = len(context_cardinality(scope))
        if not optional_at(operand.output_type, depth):
            raise AnnotationError("'!' needs an optional value", node.operand.span)
        return lqp.AssertPresentNode(
            output_type=with_optional_at(operand.output_type, depth, optional=False),
            operand=operand,
            depth=depth,
        )

    def _visit_cast(self, node: ast.Cast, scope: Scope) -> lqp.LQPNode:
        """`x::T` or `x::?T`: each element of `x`, one per row of its
        cardinality, converted to `T`, whose list levels follow `x`'s axes.
        Null and values that do not convert are checked at run time."""
        operand = self.visit(node.operand, scope)
        target = self._target_type(node.target)
        _check_castable(operand.output_type.element, target, node.span)
        return lqp.CastNode(
            output_type=cast_output_type(operand.output_type, target, cast_if=node.cast_if),
            operand=operand,
            target=target,
            cast_if=node.cast_if,
        )

    def _target_type(self, node: ast.TypeExpr) -> NqlType:
        """The type a cast's target names, relative to one element; each list
        level gets a fresh alignment."""
        match node:
            case ast.TypeName(name=name):
                element = _NAMED_TYPES.get(name)
                if element is None:
                    raise AnnotationError(f"unknown type {name!r}", node.span)
                return NqlType(element, optional=False)
            case ast.ListTypeExpr(element=element_node):
                element_type = self._target_type(element_node)
                return NqlType(
                    element_type.element,
                    (Axis(Alignment(Minted.CAST), optional=False), *element_type.cardinality),
                    optional=element_type.optional,
                )
            case ast.OptionalTypeExpr(inner=inner):
                return with_optional_at(self._target_type(inner), 0, optional=True)
            case ast.StructTypeExpr(fields=fields):
                field_defs: list[FieldDef] = []
                for name, field_node in fields:
                    if any(field_def.name == name for field_def in field_defs):
                        raise AnnotationError(f"duplicate field {name!r}", node.span)
                    field_defs.append(FieldDef(name, self._target_type(field_node)))
                return NqlType(StructType(fields=tuple(field_defs)), optional=False)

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
        if zip_depth == len(context_cardinality(scope)):
            return stored
        donor = context_input(scope)
        assert donor is not None
        return self._lift(stored, donor, zip_depth, span)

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

    def _filter(self, node: ast.Bracket, input_frame: InputFrame, scope: Scope) -> lqp.LQPNode:
        """The bracket `[p]` over `input_frame`'s input: it filters the last
        of the axes the path is walking, with `p` evaluated once per row of
        the frame's donor."""
        input_type = input_frame.input_lqp.output_type
        input_cardinality = input_type.cardinality
        depth = len(input_frame.effective_donor.output_type.cardinality)

        self._record_binder(node.binder, input_frame.input_lqp)
        predicate_scope = self._element_scope(input_frame, scope, node.binder)
        predicate = self.visit(node.expr, predicate_scope)
        predicate_type = predicate.output_type
        # The predicate starts with the donor's axes; it must be one bool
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
            input=input_frame.input_lqp,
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

    def _struct_projection(
        self, struct: ast.Struct, input_frame: InputFrame, scope: Scope
    ) -> lqp.LQPNode:
        """The step `.{...}`: `struct` applied once per row of `input_frame`."""
        self._record_binder(struct.binder, input_frame.input_lqp)
        bound_name_frame = BoundNameFrame(
            input_frame.input_lqp, bound_name=bound_name(struct.binder)
        )
        projection, _ = self._visit_struct(
            struct.fields, [*scope, input_frame, bound_name_frame], input_frame
        )
        return projection

    def _value_projection(
        self, node: ast.ValueProjection, input_frame: InputFrame, scope: Scope
    ) -> lqp.LQPNode:
        """The step `.(expr)`, typed like one projection field (docs/scope.md):
        `expr` is visited once per row of `input_frame`, so its type starts
        with the cardinality of the frame's donor. There is no node to assemble a struct: the
        value per element is its LQP."""
        self._record_binder(node.binder, input_frame.input_lqp)
        element_scope = self._element_scope(input_frame, scope, node.binder)
        return self.visit(node.expr, element_scope)

    def _skipping_null(
        self,
        input_lqp: lqp.LQPNode,
        depth: int,
        input_span: Span,
        build: Callable[[lqp.LQPNode], lqp.LQPNode],
    ) -> lqp.LQPNode:
        """A projection or filter on `input_lqp`, built by `build` from the
        input it binds. Where the value `depth` levels in, the list the step
        walks or the single value it binds, is optional, it skips null
        (docs/types.md): `build` gets the input made present, and the result
        is null where the input is. Otherwise the input is bound as it is, so
        its elements, inner lists included, may be null."""

        def build_on(present: lqp.LQPNode) -> lqp.LQPNode:
            # The input made present spans the input.
            if present is not input_lqp:
                self._spans.setdefault(present, input_span)
            return build(present)

        return skipping_null(input_lqp, depth, build_on)

    @staticmethod
    def _element_scope(
        input_frame: InputFrame, scope: Scope, binder: ast.Binder | None = None
    ) -> Scope:
        """The scope of a body evaluated once per row of `input_frame`: a
        value projection's body or a filter predicate. It is `scope` plus the
        input frame, which resolves the element's fields, and a bound-name
        frame that binds the element to the binder's name, `it` without one
        (docs/scope.md)."""
        return [
            *scope,
            input_frame,
            BoundNameFrame(input_frame.input_lqp, bound_name=bound_name(binder)),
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

        output_type = NqlType(
            StructType(fields=tuple(out_fields)), input_cardinality, optional=False
        )
        projection = lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(output_frame.entries),
            input=projection_input,
        )
        return projection, spans


# The prefixes of a distributed step's binders, for each leaf and each
# element of a list it walks: not names a query can write.
_LEAF = "$l"
_ELEMENT = "$w"


class _LeavesProjection(ast.ValueProjection):
    """A value projection over the leaves of a dynamic value, as a
    distributed step builds it (`Builder._distributed_step`): every value in
    it that is not an array, through every array level."""


def _reads_through_fallback(start: ast.Expression, scope: Scope) -> bool:
    """Whether `start` is a bare name that no frame has, so that it is read
    through the fallback to a dynamic element. A sibling that holds such a
    read is not: it names a value, as any sibling does."""
    match start:
        case ast.NameRef(name=name) if name != ast.IT:
            return not any(frame.lookup(name) is not None for frame in scope)
        case _:
            return False


def _binds_later(steps: list[ast.Step], start: int) -> bool:
    """Whether a step from `start` on binds elements: a projection, a value
    projection or a bracket."""
    return any(
        isinstance(step, ast.StructProjection | ast.ValueProjection | ast.Bracket)
        for step in steps[start:]
    )


# The types a cast's target can name.
_NAMED_TYPES: dict[str, ElementType] = {
    "int": IntType(),
    "float": FloatType(),
    "text": TextType(),
    "bool": BoolType(),
    "timestamp": TimestampType(),
    "dynamic": DynamicType(),
}

# The conversions between typed elements a cast makes, by source element.
_CONVERSIONS: dict[type, tuple[type, ...]] = {
    IntType: (IntType, FloatType, TextType),
    FloatType: (FloatType, IntType, TextType),
    TextType: (TextType, IntType, FloatType, BoolType, TimestampType),
    BoolType: (BoolType, TextType),
    TimestampType: (TimestampType, TextType),
}


def _check_castable(source: ElementType, target: NqlType, span: Span, field: str = "") -> None:
    """Raise unless a cast can convert an element of type `source` to
    `target`. A dynamic element converts to anything, and anything without
    list levels to `dynamic`. A typed element converts only to a target
    without list levels: a scalar to the scalars `_CONVERSIONS` lists, a
    struct to a struct field by field (`_check_struct_castable`). `field`
    names the field being checked, for the message."""
    where = f"field {field!r}: " if field else ""
    match source, target:
        case DynamicType(), _:
            return
        case _, NqlType(cardinality=()) if isinstance(target.element, DynamicType):
            return
        case _, NqlType(cardinality=(_, *_)):
            raise AnnotationError(f"{where}only a dynamic value can be cast to a list", span)
        case StructType(), NqlType(element=StructType() as target_struct):
            _check_struct_castable(source, target_struct, span, field)
        case StructType(), _:
            raise AnnotationError(f"{where}a struct casts only to a struct or to dynamic", span)
        case _, _ if type(target.element) in _CONVERSIONS.get(type(source), ()):
            return
        case _:
            raise AnnotationError(f"{where}cannot cast between these types", span)


def _check_struct_castable(source: StructType, target: StructType, span: Span, field: str) -> None:
    """Raise unless a struct of type `source` casts to `target`, by the rule a
    dynamic object follows: each target field is read by name, so extra
    source fields are ignored and a missing one must be optional."""
    for target_field in target.fields:
        name = f"{field}.{target_field.name}" if field else target_field.name
        target_type = target_field.field_type
        if not source.has_field(target_field.name):
            if not optional_at(target_type, 0):
                raise AnnotationError(f"field {name!r} is missing and not optional", span)
            continue
        source_type = source.get_field(target_field.name).field_type
        # A field converts as a cast of each element converts, with the
        # field's list levels on both sides; a dynamic field takes any.
        source_levels = len(source_type.cardinality)
        target_levels = len(target_type.cardinality)
        match source_type.element, target_type.element:
            case DynamicType(), _ if source_levels <= target_levels:
                continue
            case _, DynamicType() if target_levels <= source_levels:
                continue
            case _:
                pass
        if source_levels != target_levels:
            raise AnnotationError(f"field {name!r} has another number of list levels", span)
        element_target = NqlType(target_type.element, optional=target_type.optional)
        _check_castable(source_type.element, element_target, span, name)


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
