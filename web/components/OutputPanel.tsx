"use client";

import { useState } from "react";

import PlanGraph from "@/components/PlanGraph";
import ResultGrid, { ColumnMenu, fitsType, hasColumns, emptyView, type ResultView } from "@/components/ResultGrid";
import { resultJson } from "@/lib/resultJson";
import type { RunResponse, SpanInfo } from "@/lib/types";

interface Props {
  response: RunResponse | null;
  loading: boolean;
  /** Called with the query span of the plan node in focus, or null. */
  onHighlightSource: (span: SpanInfo | null) => void;
}

export default function OutputPanel({ response, loading, onHighlightSource }: Props) {
  const plan = response?.ok ? response.plan : null;
  const planGraph = response?.ok ? response.plan_graph : undefined;
  const [tab, setTab] = useState<"result" | "json" | "plan">("result");
  const [planView, setPlanView] = useState<"graph" | "text">("graph");
  const resultType = response?.ok && response.result_type && fitsType(response.result, response.result_type) ? response.result_type : null;
  // The view survives a re-run whose result has the same type.
  const typeKey = resultType ? JSON.stringify(resultType) : "";
  const [viewState, setViewState] = useState<{ key: string; view: ResultView } | null>(null);
  const view = resultType ? (viewState?.key === typeKey ? viewState.view : emptyView()) : null;
  const setView = (next: ResultView) => setViewState({ key: typeKey, view: next });
  const [menuOpen, setMenuOpen] = useState(false);
  const showColumns = tab === "result" && !loading && resultType !== null && hasColumns(resultType);

  return (
    <div className="pgOutput">
      <div className="pgOutputTabBar">
        {TABS.map(([key, label]) => (
          <button key={key} className={"tabBtn" + (tab === key ? " active" : "")} onClick={() => setTab(key)}>
            {label}
          </button>
        ))}
        {showColumns ? (
          <button className={"pgColumnsBtn" + (menuOpen ? " active" : "")} aria-expanded={menuOpen} onClick={() => setMenuOpen(!menuOpen)}>
            Columns{view && view.hidden.size > 0 ? <span className="pgColumnsCount" title={`${view.hidden.size} hidden`}>{view.hidden.size}</span> : null}
            <span aria-hidden="true"> {menuOpen ? <>&#9652;</> : <>&#9662;</>}</span>
          </button>
        ) : null}
      </div>
      {showColumns && menuOpen && resultType && view ? <ColumnMenu type={resultType} view={view} onViewChange={setView} /> : null}
      {tab !== "plan" ? (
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
          ) : tab === "result" && resultType && view ? (
            <ResultGrid value={response.result} type={resultType} view={view} onViewChange={setView} />
          ) : (
            <>
              {tab === "result" ? (
                <p className="pgResultNote">
                  {response.result_type ? (
                    <>This result&rsquo;s shape does not match its type, so it is shown as JSON.</>
                  ) : (
                    <>This result has no type to draw a table from, so it is shown as JSON.</>
                  )}
                </p>
              ) : null}
              <pre className="pgResultPre">{resultJson(response.result, 2)}</pre>
            </>
          )}
        </div>
      ) : plan === null ? (
        <div className="pgOutputBody">
          <span className="pgEmptyState">Run a valid query to inspect its LQP.</span>
        </div>
      ) : (
        <div className="pgPlanPane">
          {planGraph ? (
            <ViewToggle label="Plan view" options={PLAN_VIEWS} value={planView} onChange={setPlanView} />
          ) : null}
          {planGraph && planView === "graph" ? <PlanGraph graph={planGraph} onHighlight={onHighlightSource} /> : <pre className="pgPlanBody">{plan}</pre>}
        </div>
      )}
    </div>
  );
}

const TABS = [
  ["result", "Result"],
  ["json", "JSON"],
  ["plan", "Query Plan"],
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
