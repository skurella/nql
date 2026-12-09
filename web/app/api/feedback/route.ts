import { NextRequest, NextResponse } from "next/server";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import { BODY_LIMIT, parseFeedbackRequest } from "@/lib/feedback";
import { insertQueryRun } from "@/lib/queryStore";
import { turnstileSecretKey, verifyTurnstileToken, type TurnstileBindings } from "@/lib/turnstile";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

// Records feedback on a run, with the run's query and outcome. Anyone can
// post here: Turnstile, the size limits and a hidden field keep out bots.
export async function POST(request: NextRequest) {
  const env = (getCloudflareContext().env ?? {}) as TurnstileBindings;
  const secret = turnstileSecretKey(env);
  if (secret === null) {
    return NextResponse.json({ ok: false, error: "feedback is not set up" }, { status: 503 });
  }

  // A declared length over the limit is refused before the body is read; the
  // limit counts characters, and none takes more than 4 bytes.
  const declaredLength = Number(request.headers.get("Content-Length") ?? "0");
  if (declaredLength > BODY_LIMIT * 4) {
    return NextResponse.json({ ok: false, error: "body too large" }, { status: 413 });
  }

  const parsed = parseFeedbackRequest(await request.text());
  switch (parsed.kind) {
    case "invalid":
      return NextResponse.json({ ok: false, error: parsed.error }, { status: parsed.status });
    case "honeypot":
      return NextResponse.json({ ok: true });
    case "feedback":
      break;
  }

  const ip =
    request.headers.get("CF-Connecting-IP") ??
    request.headers.get("X-Forwarded-For")?.split(",")[0]?.trim();
  if (!(await verifyTurnstileToken(secret, parsed.token, ip))) {
    return NextResponse.json({ ok: false, error: "verification failed" }, { status: 403 });
  }

  const { outcome } = parsed;
  await insertQueryRun({
    query: parsed.query,
    ...(outcome.ok
      ? { result_json: outcome.result_json ?? undefined }
      : {
          error_kind: outcome.error.kind,
          error_message: outcome.error.message,
          error_span_start: outcome.error.span?.start,
          error_span_end: outcome.error.span?.end,
        }),
    git_sha: process.env.GIT_SHA ?? "dev",
    ip,
    user_agent: request.headers.get("User-Agent") ?? undefined,
    client_id: request.headers.get("X-Client-ID") ?? undefined,
    feedback: parsed.feedback,
  });
  return NextResponse.json({ ok: true });
}
