"use client";

import { useEffect, useMemo, useRef, useState } from "react";

import dynamic from "next/dynamic";

import Feedback from "@/components/Feedback";
import NqlCode from "@/components/NqlCode";
import OutputPanel from "@/components/OutputPanel";
import SchemaPanel from "@/components/SchemaPanel";
import type { EditorError } from "@/lib/errorMarking";
import type { SourceHighlight } from "@/lib/sourceHighlight";
import {
  ERROR_MESSAGE_LIMIT,
  QUERY_LIMIT,
  RESULT_JSON_LIMIT,
  type FeedbackOutcome,
  type FeedbackRequest,
} from "@/lib/feedback";
import { checkNqlQuery, ensureCompilerLoaded, runNqlQuery } from "@/lib/nqlCompilerClient";
import { playgroundHref, queryFromHash } from "@/lib/playgroundLink";
import type { EditorTypes } from "@/lib/typeHover";
import { resultJson } from "@/lib/resultJson";
import type { QueryCheck, RunResponse, SchemaDisplayNode, SpanInfo } from "@/lib/types";

const Editor = dynamic(() => import("@/components/Editor"), { ssr: false });

const SAVED_QUERY_KEY = "nql_playground_query";
const CHECK_DELAY_MS = 300;
// Errors wait for a longer pause than hover types: marks that come and go
// while the user is still typing are noise.
const CHECK_ERROR_DELAY_MS = 1500;

interface Props {
  examples?: string[];
  /** The standalone playground: opens shared links, keeps the query across
   *  reloads, and offers "Copy link". */
  linkable?: boolean;
  /** Turnstile's site key for the feedback form; null hides the form. */
  turnstileSiteKey: string | null;
}

type CompilerStatus = "loading" | "ready" | "error";

export default function Playground({ examples, linkable = false, turnstileSiteKey }: Props) {
  const [query, setQuery] = useState(examples?.[0] ?? "");
  const [response, setResponse] = useState<RunResponse | null>(null);
  // The last run that showed an outcome, which feedback is about; `run`
  // counts runs, so each run gets a fresh feedback form.
  const [lastRun, setLastRun] = useState<{ run: number; query: string; outcome: RunResponse } | null>(null);
  const runCount = useRef(0);
  const [editorError, setEditorError] = useState<EditorError | null>(null);
  // The plan node in focus marks the query text it came from. Spans refer to
  // the query as run, which the editor checks before showing them.
  const [ranQuery, setRanQuery] = useState<string | null>(null);
  const [sourceSpan, setSourceSpan] = useState<SpanInfo | null>(null);
  const highlight = useMemo<SourceHighlight | null>(
    () => (ranQuery !== null && sourceSpan ? { query: ranQuery, span: sourceSpan } : null),
    [ranQuery, sourceSpan],
  );
  // The last check while typing, with the query text it checked.
  const [check, setCheck] = useState<{ query: string; result: QueryCheck } | null>(null);
  const editorTypes = useMemo<EditorTypes | null>(
    () => (check?.result.spans ? { query: check.query, spans: check.result.spans } : null),
    [check],
  );
  // The text once typing has paused for CHECK_ERROR_DELAY_MS.
  const [pausedQuery, setPausedQuery] = useState<string | null>(null);
  useEffect(() => {
    const timer = setTimeout(() => setPausedQuery(query), CHECK_ERROR_DELAY_MS);
    return () => clearTimeout(timer);
  }, [query]);
  const checkError = useMemo<EditorError | null>(() => {
    if (!check?.result.error || check.query !== pausedQuery) return null;
    return { query: check.query, error: check.result.error };
  }, [check, pausedQuery]);
  const [running, setRunning] = useState(false);
  const [compilerStatus, setCompilerStatus] = useState<CompilerStatus>("loading");
  const [compilerError, setCompilerError] = useState<string | null>(null);
  const [isMac, setIsMac] = useState(false);
  const [schema, setSchema] = useState<SchemaDisplayNode[] | null>(null);
  const [linkCopied, setLinkCopied] = useState(false);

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
        setCompilerStatus("error");
        setCompilerError(error instanceof Error ? error.message : String(error));
      });
    return () => { cancelled = true; };
  }, []);

  // A shared link wins over the saved query. It is loaded, not run: opening a
  // link is not choosing to run it.
  useEffect(() => {
    if (!linkable) return;
    function loadLink() {
      const linked = queryFromHash(window.location.hash);
      if (linked === null) return false;
      setQuery(linked);
      sessionStorage.setItem(SAVED_QUERY_KEY, linked);
      // Drop the fragment so a reload keeps later edits. Deferred: on a hard
      // load this effect can run before Next patches replaceState, and the
      // unpatched call would wipe the router's history state.
      setTimeout(() => window.history.replaceState(null, "", window.location.pathname), 0);
      return true;
    }
    if (!loadLink()) setQuery(sessionStorage.getItem(SAVED_QUERY_KEY) ?? "");
    window.addEventListener("hashchange", loadLink);
    return () => window.removeEventListener("hashchange", loadLink);
  }, [linkable]);

  // The query is checked shortly after each change, without a run: only
  // parse and build the LQP, nothing executes. The editor uses
  // a check only while its text is the query that was checked.
  useEffect(() => {
    if (compilerStatus !== "ready" || !query.trim()) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      // The check is optional: a failure here only means no types and no marks.
      checkNqlQuery(query)
        .then((result) => {
          if (!cancelled) setCheck({ query, result });
        })
        .catch(() => {});
    }, CHECK_DELAY_MS);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [query, compilerStatus]);

  // Only user edits: the editor does not report changes made through `value`.
  function handleEdit(value: string) {
    setQuery(value);
    if (linkable) sessionStorage.setItem(SAVED_QUERY_KEY, value);
  }

  async function handleCopyLink() {
    const link = window.location.origin + playgroundHref(query);
    try {
      await navigator.clipboard.writeText(link);
      setLinkCopied(true);
      setTimeout(() => setLinkCopied(false), 2000);
    } catch {
      window.prompt("Copy this link:", link);
    }
  }

  async function handleRun() {
    if (!query.trim() || running || compilerStatus !== "ready") return;
    setRunning(true);
    setResponse(null);
    setLastRun(null);
    setEditorError(null);
    setRanQuery(query);
    setSourceSpan(null);
    const run = ++runCount.current;
    try {
      const outcome = await runNqlQuery(query);
      setResponse(outcome);
      if (!outcome.ok) setEditorError({ query, error: outcome.error });
      setLastRun({ run, query, outcome });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setResponse({ ok: false, error: { kind: "execution", message, span: null, snippet: null } });
    } finally {
      setRunning(false);
    }
  }

  // Sends feedback on the last run; answers an error message, or null once stored.
  async function handleFeedback(feedback: string, honeypot: string, token: string): Promise<string | null> {
    if (lastRun === null) return "No run to give feedback on.";
    // Clipped to the route's limits, so feedback on a very long query still goes through.
    const body: FeedbackRequest = {
      query: lastRun.query.slice(0, QUERY_LIMIT),
      outcome: feedbackOutcome(lastRun.outcome),
      feedback,
      turnstile_token: token,
      honeypot,
    };
    try {
      const response = await fetch("/api/feedback", {
        method: "POST",
        headers: apiHeaders(),
        body: JSON.stringify(body),
      });
      return response.ok ? null : `Feedback failed (HTTP ${response.status}).`;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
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
      <div className="pgEditorRow">
        <div className="pgEditorWrap">
          <div className="pgEditorBar">
            <span className="pgEditorLabel">editor</span>
            <span className="pgRuntimeBadge">WASM · browser</span>
          </div>
          <Editor
            value={query}
            onChange={handleEdit}
            onRun={() => void handleRun()}
            error={editorError}
            checkError={checkError}
            highlight={highlight}
            types={editorTypes}
          />
        </div>
        <SchemaPanel
          status={compilerStatus === "loading" ? "loading" : compilerStatus === "ready" ? "ready" : "unavailable"}
          schema={schema}
        />
      </div>

      <div className="pgRunRow">
        <button className="pgRunBtn" data-testid="run-button" onClick={() => void handleRun()} disabled={runDisabled}>
          <svg width="9" height="10" viewBox="0 0 10 11" fill="currentColor" aria-hidden="true">
            <path d="M0 0l10 5.5L0 11V0z"/>
          </svg>
          {runLabel}
        </button>
        {statusNote ? <span className="pgStatusNote">{statusNote}</span> : null}
        {linkable ? (
          <button
            className="pgLinkBtn"
            onClick={() => void handleCopyLink()}
            disabled={!query.trim()}
          >
            {linkCopied ? "Copied" : "Copy link"}
          </button>
        ) : null}
      </div>

      {compilerStatus === "loading" ? (
        <div className="pgLoadingPanel">Downloading Pyodide and the NQL compiler. First load takes a few seconds.</div>
      ) : compilerStatus === "error" ? (
        <div className="pgErrorPanel">Failed to load the compiler runtime{compilerError ? `: ${compilerError}` : "."}</div>
      ) : null}

      <OutputPanel response={response} loading={running} onHighlightSource={setSourceSpan} />
      {turnstileSiteKey !== null ? (
        <Feedback
          key={lastRun?.run ?? "no-run"}
          siteKey={turnstileSiteKey}
          onSubmit={handleFeedback}
          disabled={lastRun === null}
        />
      ) : null}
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
              onClick={() => setQuery(ex)}
              title={ex}
            >
              <NqlCode code={ex} />
            </button>
          ))}
        </div>
        {pane}
      </div>
    );
  }

  return pane;
}

function feedbackOutcome(outcome: RunResponse): FeedbackOutcome {
  if (!outcome.ok) {
    // The snippet repeats the query, which is sent anyway.
    const { error } = outcome;
    return { ok: false, error: { ...error, message: error.message.slice(0, ERROR_MESSAGE_LIMIT), snippet: null } };
  }
  const json = resultJson(outcome.result);
  return { ok: true, result_json: json.length > RESULT_JSON_LIMIT ? null : json };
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
