"use client";

import { useState } from "react";

import type { RunResponse } from "@/lib/types";

interface Props {
  response: RunResponse | null;
  loading: boolean;
}

export default function OutputPanel({ response, loading }: Props) {
  const plan = response?.ok ? response.plan : null;
  const [tab, setTab] = useState<"result" | "plan">("result");

  return (
    <div className="pgOutput">
      <div className="pgOutputTabBar">
        <button className={"tabBtn" + (tab === "result" ? " active" : "")} onClick={() => setTab("result")}>
          Result
        </button>
        <button className={"tabBtn" + (tab === "plan" ? " active" : "")} onClick={() => setTab("plan")}>
          Query Plan
        </button>
      </div>
      {tab === "result" ? (
        <div className="pgOutputBody">
          {loading ? (
            <span className="pgEmptyState">Running…</span>
          ) : !response ? (
            <span className="pgEmptyState">Run a query to see results.</span>
          ) : !response.ok ? (
            <>
              <div className="pgErrorBadge">{response.error.kind}</div>
              {response.error.span ? (
                <div className="pgSpanNote">at position {response.error.span.start}–{response.error.span.end}</div>
              ) : null}
              <pre className="pgErrorPre">{response.error.message}</pre>
            </>
          ) : (
            <pre className="pgResultPre">{JSON.stringify(response.result, null, 2)}</pre>
          )}
        </div>
      ) : (
        <pre className="pgPlanBody">
          {plan ?? "Run a valid query to inspect its LQP."}
        </pre>
      )}
    </div>
  );
}
