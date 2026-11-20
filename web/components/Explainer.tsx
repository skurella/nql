"use client";

import { useEffect, useMemo, useState } from "react";

import PlanGraph from "@/components/PlanGraph";
import { caption, frameLabel } from "@/lib/explainerCaption";
import { EXPLAINER_EXAMPLES, type ExplainerExample, type TraceFrame, type TraceStep } from "@/lib/explainerExamples";

const PLAY_INTERVAL_MS = 1400;

/** A caption, with the query text between backticks shown as code. */
function CaptionText({ text }: { text: string }) {
  return <>{text.split("`").map((part, i) => (i % 2 === 1 ? <code key={i}>{part}</code> : part))}</>;
}

/** The query with the current step's span marked. */
function Source({ query, step }: { query: string; step: TraceStep }) {
  const chars = Array.from(query);
  const span = step.span;
  if (!span) return <pre className="exSource">{query}</pre>;
  return (
    <pre className="exSource">
      {chars.slice(0, span.start).join("")}
      <mark className="exSpan">{chars.slice(span.start, span.end).join("")}</mark>
      {chars.slice(span.end).join("")}
    </pre>
  );
}

function NodeRef({ id }: { id: number | null }) {
  return id === null ? <span className="exNode none">not in plan</span> : <span className="exNode">%{id}</span>;
}

/** One frame of the scope; `matched` is the name a lookup found in it, if any. */
function FrameCard({ frame, matched }: { frame: TraceFrame; matched: string | null }) {
  const entryClass = (name: string) => (name === matched ? "matched" : "");
  return (
    <li className={"exFrame kind-" + frame.kind + (matched !== null ? " matched" : "")}>
      <div className="exFrameHead">
        <span className="exFrameKind">{frameLabel(frame)}</span>
        {frame.kind === "input" || frame.kind === "pipe" ? (
          <span className="exFrameBinder">
            <span className={entryClass(frame.bound_name)}>{frame.bound_name}</span> = <NodeRef id={frame.input} />
          </span>
        ) : null}
      </div>
      {frame.kind === "body" && frame.entries.length > 0 ? (
        <ul className="exEntries">
          {frame.entries.map(({ name, node }) => (
            <li key={name} className={entryClass(name)}>
              {name} &rarr; <NodeRef id={node} />
            </li>
          ))}
        </ul>
      ) : null}
      {frame.kind === "input" && frame.fields.length > 0 ? (
        <ul className="exEntries">
          {frame.fields.map((name) => {
            const access = frame.accesses.find((entry) => entry.name === name);
            return (
              <li key={name} className={access ? entryClass(name) : "unread"}>
                {name}
                {access ? (
                  <>
                    {" "}
                    &rarr; <NodeRef id={access.node} />
                  </>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}
    </li>
  );
}

function Walkthrough({ example }: { example: ExplainerExample }) {
  const { query, trace } = example;
  const steps = trace.steps;
  const [position, setPosition] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [planHeight, setPlanHeight] = useState<number | null>(null);
  const byId = useMemo(() => new Map(trace.plan.nodes.map((node) => [node.id, node])), [trace]);

  const step = steps[position];
  const atEnd = position === steps.length - 1;
  const built = useMemo(() => new Set(steps.slice(0, position + 1).flatMap((s) => s.reveal)), [steps, position]);
  const current = step.node !== undefined && step.node !== null && built.has(step.node) ? step.node : null;
  const { text, lift } = caption(query, step, byId);

  useEffect(() => {
    if (!playing) return;
    if (atEnd) {
      setPlaying(false);
      return;
    }
    const timer = setTimeout(() => setPosition((p) => p + 1), PLAY_INTERVAL_MS);
    return () => clearTimeout(timer);
  }, [playing, position, atEnd]);

  // Innermost frame on top.
  const frames = [...step.scope].reverse();

  return (
    <div className="exWalkthrough">
      <div className="exLeft">
        <Source query={query} step={step} />
        <div className="exControls" role="group" aria-label="Steps">
          <button type="button" onClick={() => setPosition((p) => Math.max(0, p - 1))} disabled={position === 0}>
            &larr; Back
          </button>
          <button
            type="button"
            onClick={() => {
              if (atEnd) setPosition(0);
              setPlaying((p) => !p || atEnd);
            }}
          >
            {playing ? "Pause" : atEnd ? "Replay" : "Play"}
          </button>
          <button type="button" onClick={() => setPosition((p) => Math.min(steps.length - 1, p + 1))} disabled={atEnd}>
            Next &rarr;
          </button>
          <span className="exCounter">
            Step {position + 1} of {steps.length}
          </span>
        </div>
        <div className="exCaption" aria-live="polite">
          <p>
            <CaptionText text={text} />
          </p>
          {lift ? <p className="exLift">{lift}</p> : null}
        </div>
        <div className="exPaneTitle">Scope</div>
        <ol className="exScope">
          {frames.map((frame) => (
            <FrameCard
              key={frame.id}
              frame={frame}
              matched={step.kind === "lookup" && frame.id === step.frame ? (step.name ?? null) : null}
            />
          ))}
        </ol>
      </div>
      <div className="exRight">
        <div className="exPaneTitle">Plan</div>
        <div className="pgPlanPane">
          <PlanGraph
            graph={trace.plan}
            height={planHeight}
            onHeightChange={setPlanHeight}
            built={built}
            current={current}
          />
        </div>
      </div>
    </div>
  );
}

/** Steps through how the builder turns each explainer query into a plan:
 * the AST node it is at, the scope, and the plan nodes built so far. */
export default function Explainer() {
  const [active, setActive] = useState(0);
  const example = EXPLAINER_EXAMPLES[active];
  return (
    <div className="explainer">
      <div className="tabBar">
        {EXPLAINER_EXAMPLES.map((ex, i) => (
          <button
            key={ex.id}
            type="button"
            className={"tabBtn" + (active === i ? " active" : "")}
            aria-pressed={active === i}
            onClick={() => setActive(i)}
          >
            {ex.title}
          </button>
        ))}
      </div>
      {/* Keyed, so switching queries starts at the first step. */}
      <Walkthrough key={example.id} example={example} />
    </div>
  );
}
