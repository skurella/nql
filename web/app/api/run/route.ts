import { NextRequest, NextResponse } from "next/server";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import { isRequestAuthenticated, type CloudflareBindings } from "@/lib/auth";
import { insertQueryRun } from "@/lib/queryStore";
import type { RunLogResponse, SpanInfo } from "@/lib/types";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

interface RunLogPayload {
  query?: unknown;
  outcome?: unknown;
}

interface ClientOutcomeSuccess {
  ok: true;
  /** The result as JSON text, stored as sent: re-encoding a parsed copy would round ints beyond 2^53. */
  result_json: string;
}

interface ClientOutcomeError {
  ok: false;
  error: {
    kind: "parse" | "annotation" | "execution";
    message: string;
    span: SpanInfo | null;
    snippet: string | null;
  };
}

type ClientOutcome = ClientOutcomeSuccess | ClientOutcomeError;

export async function POST(request: NextRequest) {
  const env = (getCloudflareContext().env ?? {}) as CloudflareBindings;
  if (!(await isRequestAuthenticated(request, env))) {
    return NextResponse.json({ ok: false, error: "unauthorized" }, { status: 401 });
  }

  const payload = (await request.json().catch(() => null)) as RunLogPayload | null;
  const query = typeof payload?.query === "string" ? payload.query : "";
  const outcome = parseClientOutcome(payload?.outcome);
  if (!query || !outcome) {
    return NextResponse.json({ ok: false, error: "invalid_payload" }, { status: 400 });
  }

  const clientId = request.headers.get("X-Client-ID") ?? undefined;
  const userAgent = request.headers.get("User-Agent") ?? undefined;
  const ip =
    request.headers.get("CF-Connecting-IP") ??
    request.headers.get("X-Forwarded-For")?.split(",")[0]?.trim();
  const gitSha = process.env.GIT_SHA ?? "dev";

  if (outcome.ok) {
    const runId = await insertQueryRun({
      query,
      result_json: outcome.result_json,
      git_sha: gitSha,
      ip,
      user_agent: userAgent,
      client_id: clientId,
    });
    const response: RunLogResponse = { ok: true, run_id: runId };
    return NextResponse.json(response);
  }

  const runId = await insertQueryRun({
    query,
    error_kind: outcome.error.kind,
    error_message: outcome.error.message,
    error_span_start: outcome.error.span?.start,
    error_span_end: outcome.error.span?.end,
    git_sha: gitSha,
    ip,
    user_agent: userAgent,
    client_id: clientId,
  });
  const response: RunLogResponse = {
    ok: false,
    run_id: runId,
    error: outcome.error,
  };
  return NextResponse.json(response);
}

function parseClientOutcome(value: unknown): ClientOutcome | null {
  if (!value || typeof value !== "object") return null;
  const candidate = value as { ok?: unknown; result_json?: unknown; error?: unknown };
  if (candidate.ok === true) {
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
