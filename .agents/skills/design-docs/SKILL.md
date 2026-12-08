---
name: design-docs
description: Conventions to follow when writing plans, design documents, or architectural discussions in this repo (e.g. files under docs/, plan files).
---

# Writing plans and design docs

These rules apply when writing prose that explains a design — the pages under `docs/`, plan files, long technical replies in chat that compare alternatives. They do not apply to API docstrings or short comments, which have their own rules.

## Be verbose with examples and specific tradeoffs

The reader is a smart engineer with limited domain background — assume roughly **one year** of experience in the relevant subfield, not twenty. Don't trust that a keyword carries meaning by itself.

- For every claim about a tradeoff, **show a worked example** of what the tradeoff means in practice. Pick a small concrete query / input / scenario and trace it through both alternatives end to end. "Design A makes column pruning easier" is not enough — show a query, then the prune step in A and in B, and what actually differs in the work the optimizer does.
- For every domain term you use ("equality saturation", "row context", "common subexpression elimination", "LCA walk"), **unpack it briefly the first time it appears** and ground it in this codebase's vocabulary. Don't link out and don't expect prior familiarity.
- Avoid hand-waving comparisons like "comparable in difficulty" or "more complex." Either pick one with a reason, or work both with examples and let the reader see which is heavier.
- When invoking analogies to other systems (Postgres, LLVM, Calcite, Substrait, etc.), **state where the parallel applies and where it breaks down**. Don't import their conclusions wholesale — the systems we're comparing against often inherit their structure from a different language or data model than NQL has, and that matters.
- Length is not a virtue but **examples are**. A long doc full of worked scenarios is better than a short doc full of conclusions. Trim the conclusions, not the examples.

## Concretely

Prefer:

> **B (two-tier):** the BinaryExpr lives inside the projection's expression bindings. The projection has an explicit input edge to `users`. The expression's row context is *structural*: an expression inside an operator runs in that operator's iteration scope. So for `users.{name, doubled_age: age * 2}`, the executor walks rows of `users`, and per row evaluates `age * 2` from the projection's bindings.

Over:

> **B:** every expression's row context is structural — it lives inside an operator, runs per row of that operator's input. No inference needed.

The first version pins down a node, an operator, and a query. The second is a slogan that only lands if you already agreed with it.

## Structure

- Start with the *question being decided* and what's been ruled out, not a conclusion or an executive summary.
- Use side-by-side comparisons when two designs are on the table — same example query, both designs, what differs.
- A "Recommendation" section is fine but should **earn the recommendation from the comparisons above it**, not assert it. If the question is genuinely open, say so.
- Mermaid diagrams are valuable when the structural difference between two designs is visual; not every doc needs one.

## Caveats

- Do not write speculative future-state docs ("when we add X, Y will be possible") unless that future state is the topic of the doc.
- Don't lift framing from existing planner literature without checking whether the framing applies to NQL's data model (which nests in ways SQL doesn't).
