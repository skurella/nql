"use client";

import { useId, useRef, useState } from "react";

import PlanGraph, { PLAN_MIN_HEIGHT } from "@/components/PlanGraph";
import ResizeHandle from "@/components/ResizeHandle";
import ResultGrid, { ColumnMenu, hasColumns } from "@/components/ResultGrid";
import { resultJson } from "@/lib/resultJson";
import { fitsType, hiddenLeafCount, viewFor, viewKey, type ResultView } from "@/lib/resultLayout";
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
  // Kept across runs and tabs, like the plan view; null while the plan sizes itself.
  const [planHeight, setPlanHeight] = useState<number | null>(null);
  const planTextRef = useRef<HTMLPreElement>(null);
  const planTextId = useId();
  const result = response?.ok ? response : null;
  const resultType = result?.result_type && fitsType(result.result, result.result_type) ? result.result_type : null;
  // Hidden, pinned and folded columns survive runs whose results have the
  // same shape, errors between them included; expanded lists belong to the
  // result they were opened in.
  const shape = resultType ? viewKey(resultType) : "";
  const [saved, setSaved] = useState<{ shape: string; result: unknown; view: ResultView } | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const [shownShape, setShownShape] = useState("");
  if (resultType !== null && shape !== shownShape) {
    // A result of another shape starts afresh, also for later runs of the old one.
    setShownShape(shape);
    if (saved?.shape !== shape) setSaved(null);
    setMenuOpen(false);
  }
  const view = resultType === null ? null : viewFor(saved, shape, result);
  const setView = (next: ResultView) => setSaved({ shape, result, view: next });
  const showColumns = tab === "result" && !loading && resultType !== null && hasColumns(resultType);
  const hiddenCount = resultType && view ? hiddenLeafCount(resultType, view) : 0;

  return (
    <div className="pgOutput">
      <div className="pgOutputTabBar">
        {TABS.map(([key, label]) => (
          <button key={key} className={"tabBtn" + (tab === key ? " active" : "")} onClick={() => setTab(key)}>
            {label}
          </button>
        ))}
        {showColumns ? (
          <button
            className={"pgColumnsBtn" + (menuOpen ? " active" : "")}
            aria-expanded={menuOpen}
            aria-controls={menuOpen ? "pgColumnMenu" : undefined}
            onClick={() => setMenuOpen(!menuOpen)}
          >
            Columns
            {hiddenCount > 0 ? (
              <span className="pgColumnsCount">
                {hiddenCount}
                <span className="pgSrOnly"> hidden</span>
              </span>
            ) : null}
            <span className="pgCaret" aria-hidden="true">
              {menuOpen ? <>&#9652;</> : <>&#9662;</>}
            </span>
          </button>
        ) : null}
      </div>
      {showColumns && menuOpen && resultType && view ? <ColumnMenu id="pgColumnMenu" type={resultType} view={view} onViewChange={setView} /> : null}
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
          {planGraph && planView === "graph" ? (
            <PlanGraph graph={planGraph} onHighlight={onHighlightSource} height={planHeight} onHeightChange={setPlanHeight} />
          ) : (
            <>
              <pre className="pgPlanBody" id={planTextId} ref={planTextRef} style={planHeight === null ? undefined : { height: planHeight }}>
                {plan}
              </pre>
              <ResizeHandle
                target={planTextRef}
                targetId={planTextId}
                label="Resize query plan"
                height={planHeight}
                min={PLAN_MIN_HEIGHT}
                onResize={setPlanHeight}
                onReset={() => setPlanHeight(null)}
              />
            </>
          )}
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
