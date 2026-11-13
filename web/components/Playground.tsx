"use client";

import { useEffect, useRef, useState } from "react";

import { type EditorView, ExternalChange } from "@uiw/react-codemirror";
import dynamic from "next/dynamic";
import { useRouter } from "next/navigation";

import Feedback from "@/components/Feedback";
import NqlCode from "@/components/NqlCode";
import OutputPanel from "@/components/OutputPanel";
import SchemaPanel from "@/components/SchemaPanel";
import type { EditorError } from "@/lib/errorMarking";
import {
  PythonRuntimeUnauthorizedError,
  ensureCompilerLoaded,
  runNqlQuery,
} from "@/lib/nqlCompilerClient";
import type { RunResponse, SchemaNode } from "@/lib/types";

const Editor = dynamic(() => import("@/components/Editor"), { ssr: false });

interface Props {
  examples?: string[];
  initialQuery?: string;
}

type CompilerStatus = "loading" | "ready" | "unauthorized" | "error";

export default function Playground({ examples, initialQuery }: Props) {
  const router = useRouter();
  const [query, setQuery] = useState(initialQuery ?? examples?.[0] ?? "");
  const [response, setResponse] = useState<RunResponse | null>(null);
  const [runId, setRunId] = useState<number | null>(null);
  const [editorError, setEditorError] = useState<EditorError | null>(null);
  const [running, setRunning] = useState(false);
  const [compilerStatus, setCompilerStatus] = useState<CompilerStatus>("loading");
  const [compilerError, setCompilerError] = useState<string | null>(null);
  const [isMac, setIsMac] = useState(false);
  const [schema, setSchema] = useState<SchemaNode[] | null>(null);
  const editorViewRef = useRef<EditorView | null>(null);
  // Whether the editor's cursor was placed by the user (or by a schema insert)
  // since the document was last replaced from outside; until then the cursor
  // sits at the start and inserts go to the end instead.
  const cursorPlacedRef = useRef(false);

  useEffect(() => { setIsMac(/Mac/i.test(navigator.platform)); }, []);

  useEffect(() => {
    let cancelled = false;
    ensureCompilerLoaded()
      .then((runtime) => {
        if (cancelled) return;
        setSchema(runtime.schema);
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
    setEditorError(null);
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
      if (!persisted.ok) setEditorError({ query, error: persisted.error });
      setRunId(persisted.run_id);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setResponse({ ok: false, run_id: 0, error: { kind: "execution", message, span: null, snippet: null } });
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

  function insertName(name: string) {
    const view = editorViewRef.current;
    if (!view) return;
    const end = view.state.doc.length;
    const { from, to } = cursorPlacedRef.current ? view.state.selection.main : { from: end, to: end };
    view.dispatch({
      changes: { from, to, insert: name },
      selection: { anchor: from + name.length },
      scrollIntoView: true,
      // Not a keystroke: an ordinary transaction would start the editor's
      // typing latch and delay the next example click from showing.
      annotations: ExternalChange.of(true),
    });
    // External changes don't reach onChange, so sync the query here.
    setQuery(view.state.doc.toString());
    cursorPlacedRef.current = true;
    // On touch screens focusing would pop up the keyboard over the schema.
    if (window.matchMedia("(pointer: fine)").matches) view.focus();
  }

  function handleKeyDown(event: React.KeyboardEvent) {
    // The editor handles its own Mod-Enter (and prevents default); this covers
    // focus elsewhere in the pane, e.g. the Run button.
    if (event.defaultPrevented) return;
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      void handleRun();
    }
  }

  const runDisabled = running || !query.trim() || compilerStatus !== "ready";
  const runLabel =
    compilerStatus === "loading" ? "Loading runtime…"
    : compilerStatus === "error" ? "Runtime failed"
    : running ? "Running…"
    : "Run";

  const statusNote =
    compilerStatus === "loading" ? "Downloading Pyodide runtime…"
    : compilerStatus === "error" ? `Runtime error${compilerError ? `: ${compilerError}` : ""}`
    : compilerStatus === "ready" ? `${isMac ? "⌘" : "Ctrl"}+Enter to run`
    : null;

  const pane = (
    <div className="pgPane" onKeyDown={handleKeyDown}>
      <div className="pgEditorWrap" onFocus={() => { cursorPlacedRef.current = true; }}>
        <div className="pgEditorBar">
          <span className="pgEditorLabel">editor</span>
          <span className="pgRuntimeBadge">WASM · browser</span>
        </div>
        <Editor
          value={query}
          onChange={setQuery}
          onRun={() => void handleRun()}
          error={editorError}
          onReady={(view) => { editorViewRef.current = view; }}
        />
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

      <OutputPanel response={response} loading={running} />
      <Feedback key={runId ?? "no-run"} onSubmit={handleFeedback} disabled={!response} />
    </div>
  );

  const workspace = (
    <div className="pgWithSchema">
      <SchemaPanel
        status={compilerStatus === "loading" ? "loading" : compilerStatus === "ready" ? "ready" : "unavailable"}
        schema={schema}
        onPick={insertName}
      />
      {pane}
    </div>
  );

  if (examples && examples.length > 0) {
    return (
      <div className="pgLayout">
        <div className="pgExampleList">
          {examples.map((ex) => (
            <button
              key={ex}
              className={"pgExampleBtn" + (query === ex ? " active" : "")}
              onClick={() => { setQuery(ex); cursorPlacedRef.current = false; }}
              title={ex}
            >
              <NqlCode code={ex} />
            </button>
          ))}
        </div>
        {workspace}
      </div>
    );
  }

  return workspace;
}

type ClientOutcomePayload =
  | { ok: true; result: unknown; plan: string }
  | { ok: false; error: { kind: "parse" | "annotation" | "execution"; message: string; span: { start: number; end: number } | null; snippet: string | null } };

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
