"use client";

import { useEffect, useMemo, useState } from "react";

import Link from "next/link";
import CodeMirror, { EditorView } from "@uiw/react-codemirror";

import NqlCode from "@/components/NqlCode";
import ResultGrid from "@/components/ResultGrid";
import SqlCode from "@/components/SqlCode";
import { playgroundHref } from "@/lib/playgroundLink";
import { nql } from "@/lib/nqlLanguage";
import type { TourExampleData } from "@/lib/tourExamples";
import { typeHover } from "@/lib/typeHover";
import { usePrefersDark } from "@/lib/usePrefersDark";

type Tab = "query" | "sql" | "result";

/**
 * A query and its recorded result in one pane. From 960px the two sit side by
 * side; below, they are tabs (CSS decides which, so there is no hydration
 * flip). An example with SQL has it behind a tab beside the query's, at every
 * width.
 */
export default function TourExample({ example }: { example: TourExampleData }) {
  const [tab, setTab] = useState<Tab>("query");
  const { sql } = example;
  const tabs: [Tab, string][] = sql
    ? [["query", "NQL"], ["sql", "SQL"], ["result", "Result"]]
    : [["query", "Query"], ["result", "Result"]];

  return (
    <div className={"tourPane" + (sql ? " tourPaneSql" : "")} data-tab={tab}>
      <div className="tourTabs">
        {tabs.map(([value, label]) => (
          <button
            key={value}
            type="button"
            data-value={value}
            aria-pressed={tab === value}
            className={"tabBtn" + (tab === value ? " active" : "")}
            onClick={() => setTab(value)}
          >
            {label}
          </button>
        ))}
      </div>
      <div className="tourHead tourHeadQuery">Query</div>
      <div className="tourHead tourHeadResult">Result</div>
      <QueryView example={example} />
      {sql ? <pre className="tourSql"><SqlCode code={sql} /></pre> : null}
      <div className="tourFoot">
        <Link className="tourTry" href={playgroundHref(example.query)}>
          Try it in the playground &rarr;
        </Link>
      </div>
      <div className="tourResult">
        <ResultGrid value={example.result} type={example.type} />
      </div>
    </div>
  );
}

/**
 * The query, read-only, with the playground editor's type hover. The server
 * renders it as highlighted text, which a CodeMirror view replaces once
 * mounted, so the query is never missing before hydration.
 */
function QueryView({ example }: { example: TourExampleData }) {
  const [mounted, setMounted] = useState(false);
  useEffect(() => setMounted(true), []);
  const dark = usePrefersDark();
  const extensions = useMemo(() => {
    const types = { query: example.query, spans: example.spans };
    return [nql(), typeHover(() => types)];
  }, [example]);
  const theme = useMemo(() => queryTheme(dark), [dark]);

  if (!mounted) {
    return <pre className="tourQuery"><NqlCode code={example.query} /></pre>;
  }
  return (
    <div className="tourQuery">
      <CodeMirror
        value={example.query}
        editable={false}
        readOnly
        extensions={extensions}
        theme={theme}
        // Highlighting and hover only: nothing else applies to a view that
        // cannot be edited.
        basicSetup={false}
      />
    </div>
  );
}

/** Plain text in the pane's font, so the view matches the server-rendered query. */
function queryTheme(dark: boolean) {
  return EditorView.theme(
    {
      "&": { backgroundColor: "transparent", color: "var(--ink-2)" },
      "&.cm-focused": { outline: "none" },
      ".cm-scroller": { fontFamily: "var(--mono)", lineHeight: "1.65" },
      ".cm-content": { padding: "0" },
      ".cm-line": { padding: "0" },
      ".cm-tooltip": { backgroundColor: "var(--surface-2)", color: "var(--ink)", border: "1px solid var(--line)" },
    },
    { dark },
  );
}
