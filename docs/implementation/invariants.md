---
type: implementation
title: "Implementation invariants"
summary: "The invariants of the plan, the builder and the executor, one line each."
---

# Implementation invariants

What the LQP builder, a rewrite of the plan and the executor may rely
on. The invariants of the language are in
[language invariants](../language/invariants.md).

1. **Single tier.** Every computation is a node in one DAG; no
   operator owns an expression. [LQP](lqp.md#single-tier)
2. **A node produces one value.** A consumer holds a direct reference
   to its producer and never reaches into it; reading one field goes
   through a `FieldAccessNode`. [LQP](lqp.md#nodes-and-edges),
   [how names become edges](name-lowering.md)
3. **Behavior is type-directed.** The builder decides from operand
   types what a node does, and no scalar operator node carries a
   row-context marker (`ListLiteralNode` and `ProjectionNode` do record
   the length of `K`, `AssertPresentNode` the level it makes present, and
   `LiftNode` how many of its donor's axes it lifts to, as `depth`). Where a struct and a list of structs differ
   only by type (field access, struct projection, filter, lift, aggregate,
   `group`, `flatten`), the executor reads the depth from the node's
   or its inputs' cardinality, not from the value's runtime shape.
   Operator kernels walk their operands' lists as they find them,
   which exact inputs make safe.
   [LQP](lqp.md#behavior-is-type-directed),
   [execution](execution.md#values-are-row-major)
4. **Exact inputs.** The operands of a multi-input scalar node have
   exactly the same cardinality; a lift is always an explicit
   `LiftNode`. [Lifts](lifts.md#exact-inputs)
5. **Every cardinality starts with `K`.** The LQP of each expression
   of the query, built inside an enclosing context `K`, has a
   cardinality that starts with `K`. A node under a `LiftNode` need
   not. [Lifts](lifts.md#pairing-by-position)
6. **Field types exclude the struct's list levels.** A struct's field
   types do not include the list levels the struct is under, and reading
   a field puts its type under them (`C ++ R`).
   [Cardinality](cardinality.md#field-type)
7. **Alignments decide no pairing.** Alignments are never compared to
   decide which rows pair; the scope decides (`zip_depth`).
   Alignments compare by object identity. A reference mints nothing,
   so an alignment may repeat in a cardinality; each minted alignment
   is minted by exactly one node, and an alignment holds nothing that
   points into the plan. [Alignments](alignments.md)
8. **Scope flows down, the result flows up.** A node never returns a
   scope, and execution has none: every name is already an edge.
   [Scope](scope.md#scope-flows-down-the-result-flows-up)
9. **Each AST node is built exactly once.**
   [How names become edges](name-lowering.md)
10. **Nodes check themselves.** An LQP node checks its structural
    invariants when it is constructed, so a rewrite that builds nodes
    is checked too. The builder checks what a query could get wrong
    before it builds a node, so a node's own check never reports a
    user's error. [LQP](lqp.md#the-other-nodes)
11. **Errors are values.** A failing node gives an error value in its
    row, and the executor raises only if the query's result holds
    one. [Execution](execution.md#errors-are-values)
12. **No optimization pass runs.** The builder produces the literal
    AST-built form. A name lowers to the node it resolved to, so
    references to a sibling field or to a bound name share that node;
    a name that needs a lift gets its own `LiftNode` over it at each
    reference.
    Expressions are never compared: a textually repeated `a + 2` is
    two `FunctionNode`s, and each read of a catalog name is its own
    `ScanNode`. [LQP](lqp.md#single-tier);
    [how names become edges](name-lowering.md) says which field reads
    share a node
13. **A node holds the declaration it applies.** An operator node
    holds the call signature the builder chose, an aggregate node
    its aggregate's call signature for the list it folds, and the
    executor resolves no operator or function by name.
14. **The pipeline does not import tooling.** Parsing, building and
    execution never import `nql/tooling`, which exports facts about a
    query for the playground and other tools. Facts kept for tooling,
    such as the LQP of each AST node and the source span of each LQP
    node, are side tables of the builder, not fields of the nodes.
15. **A `ProjectionNode` holds an input and one value, and a
    `StructNode` only its fields.** [LQP](lqp.md#a-projection-holds-its-input-and-one-value)
