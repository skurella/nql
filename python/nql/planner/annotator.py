from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.exec.ops import AGGREGATE_OPS, BINARY_OPS, UNARY_OPS
from nql.planner import ast
from nql.planner.scope import (
    BodyFrame,
    EnclosingFrame,
    InputFrame,
    InputResolution,
    ItResolution,
    PipeFrame,
    Resolution,
    SchemaFrame,
    SchemaResolution,
    Scope,
    SiblingResolution,
    context_cardinality,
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

# The postfix steps that continue a chain (docs/scope.md).
type ChainStep = ast.FieldAccess | ast.Filter | ast.Projection | ast.ValueProjection


class Annotator:
    """Walks an AST, resolving names and inferring types. Resolutions are
    tagged: a sibling reference points at the producing AST node directly,
    while an input-frame reference records the input expression plus the
    field name so the LQP builder can wrap it in a FieldAccessNode."""

    def __init__(self, catalog: SchemaCatalog) -> None:
        self._catalog = catalog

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
        # For each `group` call, its `by:` struct literal (a synthesized
        # `{*}` when omitted), so the builder builds what was annotated.
        self.group_bodies: dict[int, ast.StructLiteral] = {}

    def type_of(self, node: ast.Node) -> NqlType:
        return self.types[id(node)]

    def zip_depth_of(self, node: ast.Node) -> int | None:
        return self.zip_depths.get(id(node))

    def resolution_of(self, node: ast.Node) -> Resolution:
        return self.resolutions[id(node)]

    def star_expansion_of(self, node: ast.Star) -> StarExpansion:
        return self.star_expansions[id(node)]

    def group_body_of(self, node: ast.Call) -> ast.StructLiteral:
        return self.group_bodies[id(node)]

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
            case ast.Filter():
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
        operator = BINARY_OPS.get(node.op)
        assert operator is not None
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
        operator = UNARY_OPS.get(node.op)
        assert operator is not None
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
            case ItResolution(input_expr=input_expr):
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
        there); otherwise the value is already at `context`."""
        if zip_depth == len(context):
            return stored_type
        self.zip_depths[id(node)] = zip_depth
        return NqlType(stored_type.element, context + stored_type.cardinality[zip_depth:])

    def _visit_call(self, node: ast.Call, scope: Scope) -> NqlType:
        """
        A call resolves its name before its arguments, so the first unknown
        function in source order is reported. The functions today are the
        aggregates, which take one positional argument, and `group` (see
        `_visit_group`).

        An aggregate's result is at its context K: the cardinality of the
        innermost enclosing projection, value projection, filter predicate or
        `group` `by:` body (`()` at top level). Its operand starts with K, and
        it folds every axis of the operand past K; there must be at least one.

        - top level, `sum(courses.lectures.week)`: `(C, L)` → `()`
        - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
        - `courses.{n: count(students)}`: K = `(C,)`, `(C, S)` → `(C,)`
        - error: `sum(sum(courses.lectures.week))`, the inner sum is already `()`
        """
        # Resolve the function.
        operator = AGGREGATE_OPS.get(node.name)
        if operator is None and node.name != "group":
            raise AnnotationError(f"unknown function {node.name!r}", node.span)

        # Reject duplicate named arguments.
        seen: set[str] = set()
        for named_arg in node.named_args:
            if named_arg.name in seen:
                raise AnnotationError(f"duplicate argument {named_arg.name!r}", named_arg.span)
            seen.add(named_arg.name)

        # `group` checks its own arguments.
        if operator is None:
            return self._visit_group(node, scope)

        # Check the arguments against the signature: aggregates take exactly
        # one positional argument and no named ones.
        if node.named_args:
            raise AnnotationError(
                f"function {node.name!r} has no parameter {node.named_args[0].name!r}",
                node.named_args[0].span,
            )
        if len(node.args) != 1:
            raise AnnotationError(
                f"function {node.name!r} takes 1 argument, got {len(node.args)}", node.span
            )

        # Fold the operand's axes past the enclosing context.
        operand_type = self.visit(node.args[0], scope)
        cardinality = context_cardinality(scope)
        if len(operand_type.cardinality) <= len(cardinality):
            raise AnnotationError(
                f"aggregate '{operator.name}' operand has nothing to fold"
                " beneath the enclosing context",
                node.span,
            )

        # Type one element through the operator.
        element_type = operator.resolve(operand_type.element)
        if element_type is None:
            raise AnnotationError(
                f"aggregate '{operator.name}' not supported for this type",
                node.span,
            )
        return NqlType(element_type, cardinality)

    def _visit_filter(self, node: ast.Filter, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(context_cardinality(scope)):
            raise AnnotationError(self._singleton_message("filter", scope), node.obj.span)

        input_frame = InputFrame(input_expr=node.obj, input_type=input_type)
        predicate_scope: Scope = [*scope, *self._enclosing_frames(node), input_frame]
        predicate_type = self.visit(node.predicate, predicate_scope)
        # The predicate starts with the input's cardinality; it must be one
        # bool per element, not a list per element.
        if len(predicate_type.cardinality) != len(input_cardinality):
            raise AnnotationError(
                "filter predicate has incompatible cardinality", node.predicate.span
            )
        if not isinstance(predicate_type.element, BoolType):
            raise AnnotationError("filter predicate must be bool", node.predicate.span)
        # Output cardinality contract is documented on lqp.FilterNode.
        return NqlType(input_type.element, (*input_cardinality[:-1], Alignment()))

    def _visit_group(self, node: ast.Call, scope: Scope) -> NqlType:
        """`group(x, by: {k1, k2})`. The `by:` struct literal is the key: it
        is evaluated per element of `x` like the body of `x.{...}`, and
        elements with equal keys form a group. Each output row is the key's
        fields spliced next to `value`. Without `by:` the key is the whole
        element, as with `by: {*}`: `group` finds distinct elements and
        `value` holds each one's occurrences.

        `value` rows are the elements without the fields the key carries:
        an element field is dropped when `by:` has a field of that name
        (docs/query-language.md, Group)."""
        for named_arg in node.named_args:
            if named_arg.name != "by":
                raise AnnotationError(
                    f"function 'group' has no parameter {named_arg.name!r}", named_arg.span
                )
        if len(node.args) != 1:
            raise AnnotationError(
                f"function 'group' takes 1 positional argument, got {len(node.args)}", node.span
            )
        by = (
            node.named_args[0].expr
            if node.named_args
            else ast.StructLiteral(span=node.span, fields=[ast.Star(span=node.span)])
        )
        subject = node.args[0]

        input_type = self.visit(subject, scope)
        if not isinstance(input_type.element, StructType):
            raise AnnotationError("group requires a struct", node.span)
        input_struct = input_type.element
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(context_cardinality(scope)):
            raise AnnotationError(self._singleton_message("group", scope), node.span)
        if not isinstance(by, ast.StructLiteral):
            raise AnnotationError("'by:' must be a struct literal, e.g. by: {status}", by.span)

        # Evaluate the key per element.
        key_struct, key_spans = self._visit_projection_body(by.fields, subject, input_type, scope)
        self.group_bodies[id(node)] = by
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
        output_cardinality = (*input_cardinality[:-1], Alignment())
        return NqlType(
            StructType(fields=(*key_struct.fields, FieldDef(name="value", field_type=value_type))),
            cardinality=output_cardinality,
        )

    def _visit_pipe(self, node: ast.Pipe, scope: Scope) -> NqlType:
        """`x | e` (docs/scope.md). Both sides are visited in the pipe's own
        context, so `x | it` types as `x`."""
        self.visit(node.input, scope)
        return self.visit(node.body, [*scope, PipeFrame(node.input)])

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
        body_scope: Scope = [*scope, *self._enclosing_frames(node)]
        result_struct, _ = self._visit_projection_body(node.items, node.obj, input_type, body_scope)
        return NqlType(result_struct, input_type.cardinality)

    def _enclosing_frames(
        self, step: ast.Projection | ast.ValueProjection | ast.Filter
    ) -> list[EnclosingFrame]:
        """Frames for the elements the name steps of `step`'s chain passed
        through, outermost first (docs/scope.md): in `courses.lectures[…].{…}`,
        the course's. Each element was visited in the step's scope, so its
        type already starts with the context `K`."""
        return [
            EnclosingFrame(element_expr=element, element_type=self.type_of(element))
            for element in self._input_chain_elements(step)
        ]

    def _input_chain_elements(self, step: ChainStep) -> list[ast.Expression]:
        """The chain elements of `step`'s input, outermost first; none when
        the input was written in parentheses, which start a new chain."""
        if step.parenthesized_obj:
            return []
        return self._chain_elements(step.obj)

    def _chain_elements(self, node: ast.Expression) -> list[ast.Expression]:
        """The values whose elements the name steps up to `node` passed
        through, outermost first. A bracket, `{ }` or `( )` step keeps those
        before it; a name step on a parenthesized value still passes through
        that value's element.

        A bracket mints a fresh alignment for its input's last axis, so an
        element that has that axis is left out: its rows are not the bracket's
        (`courses.lectures` in `courses.lectures.title[…]`). This is decided
        by length, never by comparing alignments."""
        match node:
            case ast.FieldAccess(obj=obj):
                return [*self._input_chain_elements(node), obj]
            case ast.Filter():
                depth = len(self.type_of(node).cardinality)
                return [
                    element
                    for element in self._input_chain_elements(node)
                    if len(self.type_of(element).cardinality) < depth
                ]
            case ast.Projection() | ast.ValueProjection():
                return self._input_chain_elements(node)
            case _:
                return []

    def _visit_value_projection(self, node: ast.ValueProjection, scope: Scope) -> NqlType:
        """`input.(expr)`, typed like one projection item (docs/scope.md):
        `expr` is visited per element of the input, so its type starts with
        the input's cardinality."""
        input_type = self.visit(node.obj, scope)
        input_frame = InputFrame(input_expr=node.obj, input_type=input_type)
        enclosing = self._enclosing_frames(node)
        return self.visit(node.expr, [*scope, *enclosing, input_frame])

    def _visit_projection_body(
        self,
        items: list[ast.BodyItem],
        input_expr: ast.Expression,
        input_type: NqlType,
        scope: Scope,
    ) -> tuple[StructType, dict[str, Span]]:
        """The body of `input.{items}`, evaluated per element of the input:
        an input frame for the element plus a growing output frame. Also
        the `by:` body of `group`. Returns the body's element type and, per
        output field, the span of the item that produced it."""
        input_frame = InputFrame(input_expr=input_expr, input_type=input_type)

        output_frame = BodyFrame()
        item_scope: Scope = [*scope, input_frame, output_frame]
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
                        resolution = input_frame.lookup(field_def.name)
                        assert isinstance(resolution, InputResolution)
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
