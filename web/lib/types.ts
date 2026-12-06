export interface SpanInfo {
  start: number;
  end: number;
}

/** An expression's source span and inferred type, for hover in the editor. */
export interface TypedSpan extends SpanInfo {
  /** The type as a schema-style tree, as `describe_type` gives it. */
  type_tree: SchemaDisplayNode;
}

/** A query's error, as the playground shows it and the run log records it. */
export interface QueryError {
  kind: "parse" | "annotation" | "execution";
  message: string;
  span: SpanInfo | null;
  /** The query with the span underlined; null when there is no span. */
  snippet: string | null;
}

/** What the check while typing finds: parse and build the LQP, nothing runs. */
export interface QueryCheck {
  /** The query's parse or annotation error, as a run reports it; null if it has none. */
  error: (QueryError & { kind: "parse" | "annotation" }) | null;
  /** The expression types for hover; null when the query has an error or they could not be described. */
  spans: TypedSpan[] | null;
}

export interface RunSuccess {
  ok: true;
  result: unknown;
  plan: string;
  /** The plan as a DAG; undefined when it could not be drawn. */
  plan_graph?: PlanGraph;
  /** The result's type, for the Result tab; undefined when it could not be described. */
  result_type?: SchemaDisplayNode;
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
  error: QueryError;
}

export type RunResponse = RunSuccess | RunError;

/** What the playground sends `/api/run` to log a run. */
export type RunLogOutcome =
  | {
      ok: true;
      /** The result as JSON text, stored as sent: re-encoding a parsed copy would round ints beyond 2^53. */
      result_json: string;
    }
  | { ok: false; error: QueryError };

/** What `/api/run` answers once it has logged a run. */
export interface RunLogResponse {
  ok: true;
  run_id: number;
}

/** A catalog entry or field, as described by `nql.tooling.schema_display`. */
export interface SchemaDisplayNode {
  name: string;
  /** `"struct"`, the one kind with `fields`, or a primitive's name from the type catalog. */
  type: string;
  /** Whether the element may be null. */
  optional: boolean;
  /** One entry per level of list this node adds, outermost first. */
  axes: SchemaDisplayAxis[];
  fields?: SchemaDisplayNode[];
}

/** One level of list: its alignment's name, and whether the list may be null. */
export interface SchemaDisplayAxis {
  alignment: string;
  optional: boolean;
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
