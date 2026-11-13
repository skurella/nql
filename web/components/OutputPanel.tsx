"use client";

import { useState } from "react";

import PlanGraph from "@/components/PlanGraph";
import ResultTable from "@/components/ResultTable";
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
  const [resultView, setResultView] = useState<"table" | "json">("table");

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
        <>
          {response?.ok && !loading ? (
            <ViewToggle label="Result view" options={RESULT_VIEWS} value={resultView} onChange={setResultView} />
          ) : null}
          <div className="pgOutputBody">
            {loading ? (
              <span className="pgEmptyState">Running&hellip;</span>
            ) : !response ? (
              <span className="pgEmptyState">Run a query to see results.</span>
            ) : !response.ok ? (
              <>
                <div className="pgErrorBadge">{response.error.kind}</div>
                <pre className="pgErrorPre">{response.error.message}</pre>
                {response.error.snippet ? <pre className="pgErrorSnippet">{response.error.snippet}</pre> : null}
              </>
            ) : resultView === "table" ? (
              <ResultTable value={response.result} />
            ) : (
              <pre className="pgResultPre">{JSON.stringify(response.result, null, 2)}</pre>
            )}
          </div>
        </>
      ) : plan === null ? (
        <div className="pgOutputBody">
          <span className="pgEmptyState">Run a valid query to inspect its LQP.</span>
        </div>
      ) : (
        <div className="pgPlanPane">
          {planGraph ? (
            <ViewToggle label="Plan view" options={PLAN_VIEWS} value={planView} onChange={setPlanView} />
          ) : null}
          {planGraph && planView === "graph" ? <PlanGraph graph={planGraph} /> : <pre className="pgPlanBody">{plan}</pre>}
        </div>
      )}
    </div>
  );
}

const RESULT_VIEWS = [
  { value: "table", label: "Table" },
  { value: "json", label: "JSON" },
] as const;

const PLAN_VIEWS = [
  { value: "graph", label: "Graph" },
  { value: "text", label: "Text" },
] as const;

function ViewToggle<V extends string>({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: readonly { value: V; label: string }[];
  value: V;
  onChange: (value: V) => void;
}) {
  return (
    <div className="pgViewToggle" role="group" aria-label={label}>
      {options.map((option) => (
        <button
          key={option.value}
          className={value === option.value ? "active" : ""}
          aria-pressed={value === option.value}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
