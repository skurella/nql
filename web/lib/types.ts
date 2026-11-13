export interface SpanInfo {
  start: number;
  end: number;
}

export interface RunSuccess {
  ok: true;
  run_id: number;
  result: unknown;
  plan: string;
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

/** A catalog entry or field, as described by `nql.tooling.schema_display`. */
export interface SchemaDisplayNode {
  name: string;
  /** The base type: "int", "text", "struct", ... */
  type: string;
  /** One alignment name per level of list this node adds, outermost first. */
  axes: string[];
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
