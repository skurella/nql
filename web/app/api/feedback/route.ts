import { NextRequest, NextResponse } from "next/server";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import { isRequestAuthenticated, type CloudflareBindings } from "@/lib/auth";
import { updateFeedback } from "@/lib/queryStore";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export async function POST(request: NextRequest) {
  const env = (getCloudflareContext().env ?? {}) as CloudflareBindings;
  if (!(await isRequestAuthenticated(request, env))) {
    return NextResponse.json({ ok: false, error: "unauthorized" }, { status: 401 });
  }

  const body = (await request.json()) as { run_id?: unknown; feedback?: unknown };
  const runId = typeof body.run_id === "number" ? body.run_id : Number.NaN;
  const feedback = typeof body.feedback === "string" ? body.feedback : "";

  if (!Number.isInteger(runId) || runId <= 0 || !feedback.trim()) {
    return NextResponse.json({ ok: false, error: "Invalid feedback request" }, { status: 400 });
  }

  await updateFeedback(runId, feedback.trim());
  return NextResponse.json({ ok: true });
}
