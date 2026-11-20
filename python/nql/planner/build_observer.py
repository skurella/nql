from nql.planner import ast, lqp
from nql.planner.scope import Scope
from nql.span import Span


class BuildObserver:
    """Told each step of a `Builder`'s walk, in order, for tools that show
    how a query is built. Every method does nothing by default; an observer
    overrides the ones it needs. An observer reads what it is given and
    changes nothing: the walk builds the same LQP with or without one."""

    def enter(self, node: ast.Node, span: Span, scope: Scope) -> None:
        """The walk starts building `node`, whose own query text is `span`,
        in `scope`."""

    def exit(self, node: ast.Node, span: Span, scope: Scope, result: lqp.LQPNode) -> None:
        """The walk has built `node` in `scope`; its LQP is `result`."""

    def bind(self, scope: Scope, name: str, span: Span, value: lqp.LQPNode) -> None:
        """The innermost frame of `scope`, a struct literal's body or a
        projection's output frame, has bound `name` to `value`, for the item
        whose query text is `span`."""

    def lookup(
        self,
        node: ast.NameRef,
        scope: Scope,
        frame_index: int | None,
        stored: lqp.LQPNode | None,
    ) -> None:
        """`node`'s name was looked up in `scope`: found in the frame at
        `frame_index` as `stored`, or not found (both None)."""
