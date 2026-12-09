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
/**
 * Bytes of the whole request body. It only bounds what the route reads: the
 * field limits above bound what it stores, and JSON escaping can make a body
 * several times longer than its fields.
 */
export const BODY_BYTES_LIMIT = 1_000_000;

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
  /** The honeypot field: people never see or fill it in; only bots do. */
  honeypot: string;
}

/** What the route makes of a request body. */
export type ParsedFeedback =
  | { kind: "feedback"; query: string; outcome: FeedbackOutcome; feedback: string; token: string }
  /** A bot filled in the honeypot field: answered as a success, stored nowhere. */
  | { kind: "honeypot" }
  | { kind: "invalid"; status: 400 | 413; error: string };

/** Reads a request body as text, or null once it passes BODY_BYTES_LIMIT. */
export async function readBody(body: ReadableStream<Uint8Array> | null): Promise<string | null> {
  if (body === null) return "";
  const decoder = new TextDecoder();
  let text = "";
  let length = 0;
  for await (const chunk of body) {
    length += chunk.byteLength;
    if (length > BODY_BYTES_LIMIT) return null;
    text += decoder.decode(chunk, { stream: true });
  }
  return text + decoder.decode();
}

export function parseFeedbackRequest(text: string): ParsedFeedback {
  const body = parseJson(text);
  if (body === null) return invalid("body");
  if (typeof body !== "object") return invalid("body");
  const candidate = body as Partial<Record<keyof FeedbackRequest, unknown>>;

  if (nonEmptyText(candidate.honeypot) !== null) return { kind: "honeypot" };

  const query = nonEmptyText(candidate.query);
  if (query === null) return invalid("query");
  if (query.length > QUERY_LIMIT) return tooLarge("query");

  const feedback = nonEmptyText(candidate.feedback)?.trim() ?? null;
  if (feedback === null) return invalid("feedback");
  if (feedback.length > FEEDBACK_LIMIT) return tooLarge("feedback");

  const token = nonEmptyText(candidate.turnstile_token);
  if (token === null) return invalid("turnstile_token");

  const outcome = parseOutcome(candidate.outcome);
  if (outcome === null) return invalid("outcome");
  if (outcomeLength(outcome) > outcomeLimit(outcome)) return tooLarge("outcome");

  return { kind: "feedback", query, outcome, feedback, token };
}

/** The value if it is a string with more than whitespace, else null. */
function nonEmptyText(value: unknown): string | null {
  if (typeof value !== "string") return null;
  return value.trim() ? value : null;
}

/** The length of an outcome's stored text: the result's JSON or the error's message. */
function outcomeLength(outcome: FeedbackOutcome): number {
  if (outcome.ok) return outcome.result_json?.length ?? 0;
  return outcome.error.message.length;
}

function outcomeLimit(outcome: FeedbackOutcome): number {
  return outcome.ok ? RESULT_JSON_LIMIT : ERROR_MESSAGE_LIMIT;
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
