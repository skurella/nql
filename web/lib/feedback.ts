// What the playground sends /api/feedback, its size limits, and how the route
// reads it. Shared by the client, which keeps within the limits, and the route,
// which enforces them.

import type { QueryError, SpanInfo } from "./types";

/** Characters of feedback text. */
export const FEEDBACK_LIMIT = 5_000;
/** Characters of query text. */
export const QUERY_LIMIT = 10_000;
/** Characters of an error message. */
export const ERROR_MESSAGE_LIMIT = 10_000;
/** Characters of a result's JSON; a longer result is sent without it. */
export const RESULT_JSON_LIMIT = 64_000;
/** Characters of the whole request body: the fields above, with room for the JSON around them. */
export const BODY_LIMIT = 128_000;

/** The outcome of the run the feedback is about. */
export type FeedbackOutcome =
  | {
      ok: true;
      /**
       * The result as JSON text, stored as sent: re-encoding a parsed copy would
       * round ints beyond 2^53. Null when longer than RESULT_JSON_LIMIT.
       */
      result_json: string | null;
    }
  | { ok: false; error: QueryError };

/** The body of a POST to /api/feedback. */
export interface FeedbackRequest {
  query: string;
  outcome: FeedbackOutcome;
  feedback: string;
  /** The Turnstile token for this submission. */
  turnstile_token: string;
  /** A field people never see or fill in; only bots do. */
  website: string;
}

/** What the route makes of a request body. */
export type ParsedFeedback =
  | { kind: "feedback"; query: string; outcome: FeedbackOutcome; feedback: string; token: string }
  /** A bot filled in the hidden field: answered as a success, stored nowhere. */
  | { kind: "honeypot" }
  | { kind: "invalid"; status: 400 | 413; error: string };

export function parseFeedbackRequest(text: string): ParsedFeedback {
  if (text.length > BODY_LIMIT) return tooLarge("body");
  const body = parseJson(text);
  if (body === null || typeof body !== "object") return invalid("body");
  const candidate = body as Partial<Record<keyof FeedbackRequest, unknown>>;

  if (typeof candidate.website === "string" && candidate.website !== "") {
    return { kind: "honeypot" };
  }

  if (typeof candidate.query !== "string" || !candidate.query.trim()) return invalid("query");
  if (candidate.query.length > QUERY_LIMIT) return tooLarge("query");

  if (typeof candidate.feedback !== "string" || !candidate.feedback.trim()) return invalid("feedback");
  const feedback = candidate.feedback.trim();
  if (feedback.length > FEEDBACK_LIMIT) return tooLarge("feedback");

  if (typeof candidate.turnstile_token !== "string" || !candidate.turnstile_token) {
    return invalid("turnstile_token");
  }

  const outcome = parseOutcome(candidate.outcome);
  if (outcome === null) return invalid("outcome");
  if (outcome.ok && outcome.result_json !== null && outcome.result_json.length > RESULT_JSON_LIMIT) {
    return tooLarge("outcome");
  }
  if (!outcome.ok && outcome.error.message.length > ERROR_MESSAGE_LIMIT) return tooLarge("outcome");

  return { kind: "feedback", query: candidate.query, outcome, feedback, token: candidate.turnstile_token };
}

function invalid(field: string): ParsedFeedback {
  return { kind: "invalid", status: 400, error: `invalid ${field}` };
}

function tooLarge(field: string): ParsedFeedback {
  return { kind: "invalid", status: 413, error: `${field} too large` };
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

function parseOutcome(value: unknown): FeedbackOutcome | null {
  if (!value || typeof value !== "object") return null;
  const candidate = value as { ok?: unknown; result_json?: unknown; error?: unknown };
  if (candidate.ok === true) {
    if (candidate.result_json === null) return { ok: true, result_json: null };
    return isJson(candidate.result_json) ? { ok: true, result_json: candidate.result_json } : null;
  }
  if (candidate.ok === false && candidate.error && typeof candidate.error === "object") {
    const errorCandidate = candidate.error as {
      kind?: unknown;
      message?: unknown;
      span?: unknown;
      snippet?: unknown;
    };
    const kind = errorCandidate.kind;
    if (kind !== "parse" && kind !== "annotation" && kind !== "execution") {
      return null;
    }
    const message = typeof errorCandidate.message === "string" ? errorCandidate.message : "";
    const snippet = typeof errorCandidate.snippet === "string" ? errorCandidate.snippet : null;
    return {
      ok: false,
      error: { kind, message, span: parseSpan(errorCandidate.span), snippet },
    };
  }
  return null;
}

function isJson(value: unknown): value is string {
  if (typeof value !== "string") return false;
  try {
    JSON.parse(value);
    return true;
  } catch {
    return false;
  }
}

function parseSpan(value: unknown): SpanInfo | null {
  if (!value || typeof value !== "object") return null;
  const candidate = value as { start?: unknown; end?: unknown };
  if (typeof candidate.start === "number" && typeof candidate.end === "number") {
    return { start: candidate.start, end: candidate.end };
  }
  return null;
}
