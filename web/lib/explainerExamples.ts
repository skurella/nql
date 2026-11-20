import explainerTraces from "./.generated/explainerTraces.json";
import rawExamples from "./explainerExamples.json";

import type { PlanGraph } from "./types";

// The explainer's queries are in explainerExamples.json.
// scripts/explainer-traces.mjs records each one's trace at build time (after
// stage-assets), from nql/tooling/build_trace.py.

/** A name a frame binds and the plan node it holds; null when the plan does not reach it. */
export interface TraceEntry {
  name: string;
  node: number | null;
}

/** A frame of the scope at one step. `id` is the same frame in every step. */
export type TraceFrame =
  | { id: number; kind: "schema" }
  | {
      id: number;
      kind: "body";
      /** A projection's output frame, or `group`'s `by:`; else a struct literal's body. */
      output: boolean;
      entries: TraceEntry[];
    }
  | {
      id: number;
      kind: "input";
      bound_name: string;
      input: number | null;
      /** The element's field names. */
      fields: string[];
      /** The fields read so far, each with its field access. */
      accesses: TraceEntry[];
    }
  | { id: number; kind: "pipe"; bound_name: string; input: number | null };

export interface TraceStep {
  kind: "enter" | "exit" | "bind" | "lookup";
  /** The AST node's class, on `enter` and `exit`. */
  ast_kind?: string;
  span?: { start: number; end: number };
  /** The name bound or looked up. */
  name?: string;
  /** The plan node built, bound or found; absent on `enter`. */
  node?: number | null;
  /** On `lookup`: the id of the frame the name was found in, or null. */
  frame?: number | null;
  /** Innermost frame last. */
  scope: TraceFrame[];
  /** Plan nodes first reachable at this step, producers first. */
  reveal: number[];
}

export interface Trace {
  plan: PlanGraph;
  steps: TraceStep[];
}

export interface ExplainerExample {
  id: string;
  title: string;
  query: string;
  trace: Trace;
}

const traces = explainerTraces as unknown as Record<string, Trace>;

export const EXPLAINER_EXAMPLES: ExplainerExample[] = rawExamples.examples.map((example) => {
  const trace = traces[example.query];
  if (!trace) throw new Error(`No recorded trace for ${JSON.stringify(example.query)}; run npm run stage-assets`);
  return { ...example, trace };
});
