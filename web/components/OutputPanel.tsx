"use client";

import { useState } from "react";

import PlanGraph from "@/components/PlanGraph";
import type { RunResponse } from "@/lib/types";

interface Props {
  response: RunResponse | null;
  loading: boolean;
}

export default function OutputPanel({ response, loading }: Props) {
  const plan = response?.ok ? response.plan : null;
  const planGraph = response?.ok ? response.plan_graph : undefined;
  const [tab, setTab] = useState<"result" | "plan">("result");
  const [planView, setPlanView] = useState<"graph" | "text">("graph");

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
              <pre className="pgErrorPre">{response.error.message}</pre>
              {response.error.snippet ? <pre className="pgErrorSnippet">{response.error.snippet}</pre> : null}
            </>
          ) : (
            <pre className="pgResultPre">{JSON.stringify(response.result, null, 2)}</pre>
          )}
        </div>
      ) : plan === null ? (
        <pre className="pgPlanBody">Run a valid query to inspect its LQP.</pre>
      ) : (
        <div className="pgPlanPane">
          {planGraph ? (
            <div className="pgPlanViewToggle" role="group" aria-label="Plan view">
              <button className={planView === "graph" ? "active" : ""} aria-pressed={planView === "graph"} onClick={() => setPlanView("graph")}>
                Graph
              </button>
              <button className={planView === "text" ? "active" : ""} aria-pressed={planView === "text"} onClick={() => setPlanView("text")}>
                Text
              </button>
            </div>
          ) : null}
          {planGraph && planView === "graph" ? <PlanGraph graph={planGraph} /> : <pre className="pgPlanBody">{plan}</pre>}
        </div>
      )}
    </div>
  );
}
