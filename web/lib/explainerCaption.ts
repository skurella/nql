import type { TraceFrame, TraceStep } from "./explainerExamples";
import type { PlanGraphNode } from "./types";

// Captions for the explainer's steps, from the facts each step records.
// Query text in a caption is between backticks; the page shows it as code.

const AST_LABELS: Record<string, string> = {
  Literal: "literal",
  StructLiteral: "struct literal",
  FieldAccess: "field access",
  BinaryExpr: "expression",
  UnaryExpr: "expression",
  Bracket: "filter",
  Call: "call",
  NameRef: "name",
  Projection: "projection",
  Pipe: "pipe",
  ValueProjection: "value projection",
};

/** The query text of a span, by code point as spans count. */
export function spanText(query: string, span: { start: number; end: number }): string {
  return Array.from(query).slice(span.start, span.end).join("");
}

/** What a frame is, in words (docs/scope.md). */
export function frameLabel(frame: TraceFrame): string {
  switch (frame.kind) {
    case "schema":
      return "schema";
    case "body":
      return frame.output ? "output frame" : "struct literal body";
    case "input":
      return "input frame";
    case "pipe":
      return "pipe frame";
  }
}

function nodeName(id: number | null | undefined, byId: Map<number, PlanGraphNode>): string {
  if (id === null || id === undefined) return "a node outside the plan";
  const node = byId.get(id);
  return node ? `%${id} (${node.kind}${node.detail ? " " + node.detail : ""})` : `%${id}`;
}

export interface Caption {
  /** What the step does. */
  text: string;
  /** Why a lift appeared at this step, if one did. */
  lift?: string;
}

export function caption(query: string, step: TraceStep, byId: Map<number, PlanGraphNode>): Caption {
  const what = step.span ? "`" + spanText(query, step.span) + "`" : "";
  const label = step.ast_kind ? (AST_LABELS[step.ast_kind] ?? step.ast_kind) : "";
  let text: string;
  switch (step.kind) {
    case "enter":
      text = `Build the ${label} ${what}.`;
      break;
    case "exit":
      text = `The ${label} ${what} is ${nodeName(step.node, byId)}.`;
      break;
    case "bind": {
      text = `The ${frameLabel(step.scope[step.scope.length - 1])} binds \`${step.name}\` to ${nodeName(step.node, byId)}.`;
      break;
    }
    case "lookup": {
      const index = step.scope.findIndex((frame) => frame.id === step.frame);
      if (index < 0) {
        text = `Look up \`${step.name}\`: not in scope.`;
      } else {
        const passed = step.scope.length - 1 - index;
        const walk = passed === 0 ? "" : ` after ${passed} inner frame${passed === 1 ? "" : "s"}`;
        text = `Look up \`${step.name}\`: found in the ${frameLabel(step.scope[index])}${walk}, as ${nodeName(step.node, byId)}.`;
      }
      break;
    }
  }
  const lift = step.reveal.map((id) => byId.get(id)).find((node) => node?.kind === "lift");
  if (!lift) return { text };
  const zipped = lift.alignments.slice(0, lift.zip_depth ?? 0);
  const zip =
    zipped.length === 0
      ? "the same value for every row of its donor"
      : `zipped with its donor on ${zipped.join(", ")} and broadcast over the rest`;
  return { text, lift: `%${lift.id} lifts the value to the enclosing context: ${zip}.` };
}
