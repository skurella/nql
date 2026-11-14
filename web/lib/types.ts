export interface SpanInfo {
  start: number;
  end: number;
}

/** An expression's source span and inferred type, for hover in the editor. */
export interface TypedSpan extends SpanInfo {
  /** The type as a schema-style tree, as `describe_type` gives it. */
  type_tree: SchemaDisplayNode;
}

/** What the check while typing finds: parse and annotate, nothing runs. */
export interface QueryCheck {
  /** The query's parse or annotation error, as a run reports it; null if it has none. */
  error: (RunError["error"] & { kind: "parse" | "annotation" }) | null;
  /** The expression types for hover; null when the query has an error or they could not be described. */
  spans: TypedSpan[] | null;
}

export interface RunSuccess {
  ok: true;
  run_id: number;
  result: unknown;
  plan: string;
  /** The plan as a DAG; only on outcomes computed in the browser. */
  plan_graph?: PlanGraph;
  /** The result's type, for the Result tab; only on outcomes computed in the browser. */
  result_type?: SchemaDisplayNode | null;
}

/** An LQP node; `id` is its `%N` number in the text plan. */
export interface PlanGraphNode {
  id: number;
  kind: string;
  detail?: string;
  type: string;
  /** Alignment names of the output cardinality, outermost first; empty for a singleton. */
  alignments: string[];
  /** A lift's count of leading levels zipped with its donor; absent on other kinds. */
  zip_depth?: number;
  /** The output type as a schema-style tree, alignments named as in `alignments`. */
  type_tree: SchemaDisplayNode;
  /** The query text the node came from (code-point offsets into the query). */
  span?: SpanInfo;
}

/** A producer-to-consumer edge; `role` is the consumer's input slot. */
export interface PlanGraphEdge {
  source: number;
  target: number;
  role: string;
  /** Gives the consumer its shape rather than data (projection input, lift donor). */
  shape?: boolean;
}

export interface PlanGraph {
  root: number;
  nodes: PlanGraphNode[];
  edges: PlanGraphEdge[];
}

export interface RunError {
  ok: false;
  run_id: number;
  error: {
    kind: "parse" | "annotation" | "execution";
    message: string;
    span: SpanInfo | null;
    /** The query with the span underlined; null when there is no span. */
    snippet: string | null;
  };
}

export type RunResponse = RunSuccess | RunError;

/** What `/api/run` answers once it has logged a run. */
export type RunLogResponse = { ok: true; run_id: number } | RunError;

/** A catalog entry or field, as described by `nql.tooling.schema_display`. */
export interface SchemaDisplayNode {
  name: string;
  type: "struct" | "int" | "float" | "text" | "bool" | "timestamp";
  /** One alignment name per level of list this node adds, outermost first. */
  alignments: string[];
  fields?: SchemaDisplayNode[];
}

export interface QueryRunRecord {
  id: number;
  created_at: string;
  query: string;
  result_json?: string;
  error_kind?: string;
  error_message?: string;
  error_span_start?: number;
  error_span_end?: number;
  git_sha?: string;
  ip?: string;
  user_agent?: string;
  client_id?: string;
  feedback?: string;
}
