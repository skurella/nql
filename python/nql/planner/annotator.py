from dataclasses import replace
from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.exec.ops import AGGREGATE_OPS, BINARY_OPS, UNARY_OPS
from nql.planner import ast
from nql.planner.scope import (
    BodyFrame,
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
    aggregate_cardinality,
    lift_cardinality,
    lower_cardinality,
)

# InputResolutions for the names a `*` expands to, in input field order
# (skipping fields the projection has already emitted). Each carries the
# field's effective type so the LQP builder can lower without re-doing
# cardinality work.
type StarExpansion = tuple[InputResolution, ...]


class Annotator:
    """Walks an AST, resolving names and inferring types. Resolutions are
    tagged: a sibling reference points at the producing AST node directly,
    while an input-frame reference records the input expression plus the
    field name so the LQP builder can wrap it in a FieldAccessNode."""

    def __init__(self, catalog: SchemaCatalog) -> None:
        self._catalog = catalog

        # Inferred output type per AST node.
        self.types: dict[int, NqlType] = {}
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

    def resolution_of(self, node: ast.Node) -> Resolution:
        return self.resolutions[id(node)]

    def star_expansion_of(self, node: ast.Star) -> StarExpansion:
        return self.star_expansions[id(node)]

    def group_body_of(self, node: ast.Call) -> ast.StructLiteral:
        return self.group_bodies[id(node)]

    def annotate(self, node: ast.Expression) -> NqlType:
        return self.visit(node, [SchemaFrame(self._catalog)])

    def visit(
        self, node: ast.Expression, scope: Scope, parent_cardinality: Cardinality = ()
    ) -> NqlType:
        match node:
            case ast.Literal():
                result = self._visit_literal(node)
            case ast.StructLiteral():
                result = self._visit_struct_literal(node, scope, parent_cardinality)
            case ast.FieldAccess():
                result = self._visit_field_access(node, scope)
            case ast.BinaryExpr():
                result = self._visit_binary_expr(node, scope)
            case ast.UnaryExpr():
                result = self._visit_unary_expr(node, scope)
            case ast.Filter():
                result = self._visit_filter(node, scope)
            case ast.Call():
                result = self._visit_call(node, scope, parent_cardinality)
            case ast.NameRef():
                result = self._visit_name_ref(node, scope)
            case ast.Projection():
                result = self._visit_projection(node, scope)
            case ast.Pipe():
                result = self._visit_pipe(node, scope, parent_cardinality)
            case ast.ValueProjection():
                result = self._visit_value_projection(node, scope)
            case _:
                assert_never(node)
        self.types[id(node)] = result
        return result

    def _visit_literal(self, node: ast.Literal) -> NqlType:
        match node.value:
            case bool():
                return BoolType()
            case int():
                return IntType()
            case float():
                return FloatType()
            case str():
                return TextType()
            case _ as unreachable:
                raise AnnotationError(f"unexpected literal type: {type(unreachable)}", node.span)

    def _visit_field_access(self, node: ast.FieldAccess, scope: Scope) -> NqlType:
        obj_type = self.visit(node.obj, scope)
        if not isinstance(obj_type, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        if not obj_type.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        return lift_cardinality(obj_type.get_field(node.name).field_type, obj_type.cardinality)

    def _visit_binary_expr(self, node: ast.BinaryExpr, scope: Scope) -> NqlType:
        left_type = self.visit(node.left, scope)
        right_type = self.visit(node.right, scope)
        operator = BINARY_OPS.get(node.op)
        assert operator is not None
        result = operator.resolve(left_type, right_type)
        if result is None:
            raise AnnotationError(f"operator '{node.op}' not supported for these types", node.span)
        return result

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope) -> NqlType:
        operand_type = self.visit(node.operand, scope)
        operator = UNARY_OPS.get(node.op)
        assert operator is not None
        result = operator.resolve(operand_type)
        if result is None:
            raise AnnotationError(f"unary '{node.op}' not supported for this type", node.span)
        return result

    def _visit_struct_literal(
        self, node: ast.StructLiteral, scope: Scope, parent_cardinality: Cardinality
    ) -> NqlType:
        """
        A struct literal inherits its parent cardinality: projection bodies pass the projection
        input K, while top-level and non-projection contexts pass ().

        Field types are visited in effective form, then fitted into K before being stored
        relative to K:

        - field `name: text @ K` stores as `text @ ()`
        - field `tag: int @ ()` lifts to `int @ K`, then stores as `int @ ()`
        - nested field `orders: {...} @ (K, B)` stores as `{...} @ (B,)`
        - divergent field `returns: int @ (A, C)` in a struct at `(A, B)`
          lifts to `int @ (A, B, C)`, then stores as `int @ (C,)`
        """

        frame = BodyFrame()
        inner_scope: Scope = [*scope, frame]
        struct_items: list[tuple[ast.StructItem, NqlType]] = []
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
            item_type = self.visit(item.expr, inner_scope, parent_cardinality)
            frame.entries.append((item.name, SiblingResolution(item.expr)))
            struct_items.append((item, item_type))

        out_fields: list[FieldDef] = []
        for item, item_type in struct_items:
            if parent_cardinality:
                item_type = self._lift_or_error(
                    item_type,
                    parent_cardinality,
                    f"field {item.name!r} has incompatible cardinality",
                    item.span,
                )
                item_type = lower_cardinality(item_type, parent_cardinality)
            out_fields.append(FieldDef(name=item.name, field_type=item_type))
        return StructType(fields=tuple(out_fields), cardinality=parent_cardinality)

    def _visit_name_ref(self, node: ast.NameRef, scope: Scope) -> NqlType:
        resolution = resolve(scope, node.name)
        if resolution is None:
            raise AnnotationError(f"name {node.name!r} not in scope", node.span)
        self.resolutions[id(node)] = resolution
        match resolution:
            case SiblingResolution(producer=producer):
                return self.types[id(producer)]
            case InputResolution(field_type=field_type):
                return field_type
            case SchemaResolution(nql_type=nql_type):
                return nql_type
            case ItResolution(input_expr=input_expr):
                return self.types[id(input_expr)]

    def _visit_call(self, node: ast.Call, scope: Scope, parent_cardinality: Cardinality) -> NqlType:
        """
        A call resolves its name before its arguments, so the first unknown
        function in source order is reported. The functions today are the
        aggregates, which take one positional argument, and `group` (see
        `_visit_group`).

        An aggregate folds every operand axis it does not share with its
        context K: the row cardinality of the innermost enclosing projection,
        value projection, filter predicate or `group` `by:` body (`()` at top
        level). The result is at the shared prefix of the operand and K, and at
        least one axis must be folded.

        - top level, `sum(courses.lectures.week)`: `(C, L)` → `()`
        - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
        - `courses.{n: count(students)}`: K = `(C,)`, `(S,)` → `()`, lifted per course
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

        # Fold the operand's axes beneath the enclosing context.
        operand_type = self.visit(node.args[0], scope, parent_cardinality)
        cardinality = aggregate_cardinality(operand_type.cardinality, context_cardinality(scope))
        if cardinality is None:
            raise AnnotationError(
                f"aggregate '{operator.name}' operand has no axis to fold"
                " beneath the enclosing context",
                node.span,
            )

        # Type one element through the operator.
        element_type = operator.resolve(replace(operand_type, cardinality=()))
        if element_type is None:
            raise AnnotationError(
                f"aggregate '{operator.name}' not supported for this type",
                node.span,
            )
        return replace(element_type, cardinality=cardinality)

    def _visit_filter(self, node: ast.Filter, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        input_cardinality = input_type.cardinality
        if not input_cardinality:
            raise AnnotationError("filter requires a non-singleton input", node.obj.span)

        input_frame = InputFrame(input_expr=node.obj, input_type=input_type)
        predicate_scope: Scope = [*scope, input_frame]
        predicate_type = self.visit(node.predicate, predicate_scope)
        lifted_predicate_type = self._lift_or_error(
            predicate_type,
            input_cardinality,
            "filter predicate has incompatible cardinality",
            node.predicate.span,
        )
        # The predicate must align exactly to the input. lift_cardinality will
        # extend cardinality with disjoint axes (e.g. predicate over an unrelated
        # table), so an explicit equality check is needed beyond _lift_or_error.
        if lifted_predicate_type.cardinality != input_cardinality:
            raise AnnotationError(
                "filter predicate has incompatible cardinality", node.predicate.span
            )
        if not isinstance(lifted_predicate_type, BoolType):
            raise AnnotationError("filter predicate must be bool", node.predicate.span)
        # Output cardinality contract is documented on lqp.FilterNode.
        return replace(input_type, cardinality=(*input_cardinality[:-1], Alignment()))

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
        if not isinstance(input_type, StructType):
            raise AnnotationError("group requires a struct", node.span)
        input_cardinality = input_type.cardinality
        if not input_cardinality:
            raise AnnotationError("group requires a non-singleton input", node.span)
        if not isinstance(by, ast.StructLiteral):
            raise AnnotationError("'by:' must be a struct literal, e.g. by: {status}", by.span)

        # Evaluate the key per element.
        key_type, key_spans = self._visit_projection_body(by.fields, subject, input_type, scope)
        self.group_bodies[id(node)] = by
        # `by` is not visited as a struct literal; it is typed as a body over
        # the element, the type the builder's key projection has.
        self.types[id(by)] = key_type

        # A key cannot be named `value`, whether written out or expanded by `*`.
        if key_type.has_field("value"):
            raise AnnotationError(
                "group key 'value' conflicts with group value field", key_spans["value"]
            )

        # A key named like an element field must be that field, because the
        # field is dropped from `value` rows.
        def renames_element_field(item: ast.BodyItem) -> bool:
            match item:
                case ast.StructItem(name=name, expr=ast.NameRef(name=read)):
                    return input_type.has_field(name) and read != name
                case ast.StructItem(name=name):
                    return input_type.has_field(name)
                case ast.Star():
                    return False

        if renamed := next((item for item in by.fields if renames_element_field(item)), None):
            assert isinstance(renamed, ast.StructItem)
            raise AnnotationError(
                f"group key {renamed.name!r} is named like an element field but does not"
                " read it; rename the key",
                renamed.span,
            )

        # Splice the key next to `value`, which drops the fields the key carries.
        key_names = {key_field.name for key_field in key_type.fields}
        value_type = StructType(
            fields=tuple(f for f in input_type.fields if f.name not in key_names),
            cardinality=(Alignment(),),
        )
        output_cardinality = (*input_cardinality[:-1], Alignment())
        return StructType(
            fields=(*key_type.fields, FieldDef(name="value", field_type=value_type)),
            cardinality=output_cardinality,
        )

    def _visit_pipe(self, node: ast.Pipe, scope: Scope, parent_cardinality: Cardinality) -> NqlType:
        """`x | e` (docs/scope.md). Both sides stand in the pipe's own
        position and take its parent cardinality, so `x | it` types as `x`."""
        self.visit(node.input, scope, parent_cardinality)
        return self.visit(node.body, [*scope, PipeFrame(node.input)], parent_cardinality)

    def _visit_projection(self, node: ast.Projection, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        result, _ = self._visit_projection_body(node.items, node.obj, input_type, scope)
        return result

    def _visit_value_projection(self, node: ast.ValueProjection, scope: Scope) -> NqlType:
        """`input.(expr)`, typed like one projection item (docs/scope.md)."""
        input_type = self.visit(node.obj, scope)
        input_frame = InputFrame(input_expr=node.obj, input_type=input_type)
        expr_scope: Scope = [*scope, input_frame]
        expr_type = self.visit(node.expr, expr_scope, input_type.cardinality)
        lifted_type = self._lift_or_error(
            expr_type,
            input_type.cardinality,
            "value projection has incompatible cardinality",
            node.expr.span,
        )
        relative_type = lower_cardinality(lifted_type, input_type.cardinality)
        _check_row_axes(relative_type, input_type, expr_scope, "value projection", node.expr.span)
        return lifted_type

    def _visit_projection_body(
        self,
        items: list[ast.BodyItem],
        input_expr: ast.Expression,
        input_type: NqlType,
        scope: Scope,
    ) -> tuple[StructType, dict[str, Span]]:
        """The body of `input.{items}`, evaluated per element of the input:
        an input frame for the element plus a growing output frame. Also
        the `by:` body of `group`. Returns the body's type and, per output
        field, the span of the item that produced it."""
        input_frame = InputFrame(input_expr=input_expr, input_type=input_type)

        output_frame = BodyFrame()
        item_scope: Scope = [*scope, input_frame, output_frame]
        out_fields: list[FieldDef] = []
        seen: set[str] = set()
        spans: dict[str, Span] = {}

        for item in items:
            match item:
                case ast.Star():
                    if not isinstance(input_type, StructType):
                        raise AnnotationError("'*' needs a struct input to expand", item.span)
                    expansion: list[InputResolution] = []
                    for field_def in input_type.fields:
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
                    expr_type = self.visit(expr, item_scope, input_type.cardinality)
                    lifted_type = self._lift_or_error(
                        expr_type,
                        input_type.cardinality,
                        f"binding {name!r} has incompatible cardinality",
                        item.span,
                    )
                    relative_type = lower_cardinality(lifted_type, input_type.cardinality)
                    _check_row_axes(
                        relative_type, input_type, item_scope, f"binding {name!r}", item.span
                    )
                    out_fields.append(FieldDef(name=name, field_type=relative_type))
                    seen.add(name)
                    spans[name] = item.span
                    output_frame.entries.append((name, SiblingResolution(expr)))

        return StructType(fields=tuple(out_fields), cardinality=input_type.cardinality), spans

    @staticmethod
    def _lift_or_error(
        nql_type: NqlType, parent_cardinality: Cardinality, message: str, span: Span
    ) -> NqlType:
        try:
            return lift_cardinality(nql_type, parent_cardinality)
        except AssertionError as exc:
            if detail := str(exc):
                message = f"{message}: {detail}"
            raise AnnotationError(message, span) from None


def _check_row_axes(
    relative_type: NqlType, input_type: NqlType, scope: Scope, what: str, span: Span
) -> None:
    """A value computed per element of an input with rows (a projection item or
    a value projection) cannot carry, at any depth, an axis of the input or of
    an enclosing row: that happens when a name from an enclosing row is read in
    a body that runs once for all of that row's elements (it holds the whole
    column), or when an ancestor row is embedded in its own child row. Either
    way its type repeats the axis. (A body over a single struct keeps full
    types; its result is checked where it is used per element of rows.)"""
    if not input_type.cardinality:
        return
    row_axes = {
        axis
        for frame in scope
        if isinstance(frame, InputFrame)
        for axis in frame.input_type.cardinality
    }
    if _mentions_axes(relative_type, row_axes):
        raise AnnotationError(
            f"{what} reads a value of an enclosing row inside a projection over rows"
            " unrelated to that row, or embeds an ancestor row in its own child row;"
            " this is not supported yet",
            span,
        )


def _mentions_axes(nql_type: NqlType, axes: set[Alignment]) -> bool:
    """Whether `nql_type` has any of `axes` in its cardinality or in the
    cardinality of a nested field, at any depth."""
    if not axes.isdisjoint(nql_type.cardinality):
        return True
    return isinstance(nql_type, StructType) and any(
        _mentions_axes(field_def.field_type, axes) for field_def in nql_type.fields
    )
