"use client";

import { useEffect, useState } from "react";

import dynamic from "next/dynamic";
import { useRouter } from "next/navigation";

import Feedback from "@/components/Feedback";
import PlanView from "@/components/PlanView";
import Results from "@/components/Results";
import Schema from "@/components/Schema";
import {
  PythonRuntimeUnauthorizedError,
  ensureCompilerLoaded,
  runNqlQuery,
} from "@/lib/nqlCompilerClient";
import type { RunResponse, SchemaEntry } from "@/lib/types";

const Editor = dynamic(() => import("@/components/Editor"), { ssr: false });

interface Props {
  initialSchema: SchemaEntry[];
}

type CompilerStatus = "loading" | "ready" | "unauthorized" | "error";

export default function Playground({ initialSchema }: Props) {
  const router = useRouter();
  const [query, setQuery] = useState(initialSchema[0]?.examples[0] ?? "");
  const [response, setResponse] = useState<RunResponse | null>(null);
  const [runId, setRunId] = useState<number | null>(null);
  const [running, setRunning] = useState(false);
  const [compilerStatus, setCompilerStatus] = useState<CompilerStatus>("loading");
  const [compilerError, setCompilerError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    ensureCompilerLoaded()
      .then(() => {
        if (cancelled) return;
        setCompilerStatus("ready");
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        if (error instanceof PythonRuntimeUnauthorizedError) {
          setCompilerStatus("unauthorized");
          router.refresh();
          return;
        }
        setCompilerStatus("error");
        setCompilerError(error instanceof Error ? error.message : String(error));
      });
    return () => { cancelled = true; };
  }, [router]);

  async function handleRun() {
    if (!query.trim() || running || compilerStatus !== "ready") return;
    setRunning(true);
    setResponse(null);
    setRunId(null);
    try {
      const localOutcome = await runNqlQuery(query);
      const logResponse = await fetch("/api/run", {
        method: "POST",
        headers: apiHeaders(),
        body: JSON.stringify({ query, outcome: stripRunId(localOutcome) }),
      });
      if (logResponse.status === 401) {
        setCompilerStatus("unauthorized");
        router.refresh();
        return;
      }
      if (!logResponse.ok) throw new Error(`Failed to log run (HTTP ${logResponse.status})`);
      const persisted = (await logResponse.json()) as RunResponse;
      setResponse(persisted);
      setRunId(persisted.run_id);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setResponse({ ok: false, run_id: 0, error: { kind: "execution", message, span: null } });
    } finally {
      setRunning(false);
    }
  }

  async function handleFeedback(feedback: string) {
    if (runId !== null) {
      await fetch("/api/feedback", {
        method: "POST",
        headers: apiHeaders(),
        body: JSON.stringify({ run_id: runId, feedback }),
      });
    }
  }

  function handleKeyDown(event: React.KeyboardEvent) {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      void handleRun();
    }
  }

  const plan = response?.ok ? response.plan : null;
  const runDisabled = running || !query.trim() || compilerStatus !== "ready";
  const runLabel =
    compilerStatus === "loading" ? "Loading runtime…"
    : compilerStatus === "error" ? "Runtime failed"
    : running ? "Running…"
    : "Run";

  const statusNote =
    compilerStatus === "loading" ? "Downloading Pyodide runtime…"
    : compilerStatus === "error" ? `Runtime error${compilerError ? `: ${compilerError}` : ""}`
    : compilerStatus === "ready" ? "Ctrl+Enter to run"
    : null;

  return (
    <div className="pgLayout" onKeyDown={handleKeyDown}>
      <div>
        <div className="pgSidebarLabel">Examples</div>
        <Schema entries={initialSchema} activeExample={query} onExample={setQuery} />
      </div>
      <div className="pgPane">
        <div className="pgEditorWrap">
          <div className="pgEditorBar">
            <span className="pgEditorLabel">editor</span>
            <span className="pgRuntimeBadge">WASM · browser</span>
          </div>
          <Editor value={query} onChange={setQuery} />
        </div>

        <div className="pgRunRow">
          <button className="pgRunBtn" onClick={() => void handleRun()} disabled={runDisabled}>
            <svg width="9" height="10" viewBox="0 0 10 11" fill="currentColor" aria-hidden="true">
              <path d="M0 0l10 5.5L0 11V0z"/>
            </svg>
            {runLabel}
          </button>
          {statusNote ? <span className="pgStatusNote">{statusNote}</span> : null}
        </div>

        {compilerStatus === "loading" ? (
          <div className="pgLoadingPanel">Downloading Pyodide and the NQL compiler. First load takes a few seconds.</div>
        ) : compilerStatus === "error" ? (
          <div className="pgErrorPanel">Failed to load the compiler runtime{compilerError ? `: ${compilerError}` : "."}</div>
        ) : null}

        <Results response={response} loading={running} />
        <PlanView plan={plan} />
        <Feedback key={runId ?? "no-run"} onSubmit={handleFeedback} disabled={!response} />
      </div>
    </div>
  );
}

type ClientOutcomePayload =
  | { ok: true; result: unknown; plan: string }
  | { ok: false; error: { kind: "parse" | "annotation" | "execution"; message: string; span: { start: number; end: number } | null } };

function stripRunId(outcome: RunResponse): ClientOutcomePayload {
  if (outcome.ok) return { ok: true, result: outcome.result, plan: outcome.plan };
  return { ok: false, error: outcome.error };
}

function apiHeaders(): HeadersInit {
  return { "Content-Type": "application/json", "X-Client-ID": clientId() };
}

function clientId(): string {
  const existing = localStorage.getItem("nql_client_id");
  if (existing) return existing;
  const id = crypto.randomUUID();
  localStorage.setItem("nql_client_id", id);
  return id;
}
