"use client";

import { useEffect, useMemo, useState } from "react";

import Link from "next/link";
import CodeMirror, { EditorView } from "@uiw/react-codemirror";

import { usePrefersDark } from "@/components/Editor";
import NqlCode from "@/components/NqlCode";
import ResultGrid from "@/components/ResultGrid";
import { playgroundHref } from "@/lib/playgroundLink";
import { nql } from "@/lib/nqlLanguage";
import type { TourExampleData } from "@/lib/tourExamples";
import { typeHover } from "@/lib/typeHover";

const TABS = [
  ["query", "Query"],
  ["result", "Result"],
] as const;

/**
 * A query and its recorded result in one pane. From 960px the two sit side by
 * side under column headers; below, they are tabs (CSS decides which, so there
 * is no hydration flip).
 */
export default function TourExample({ example }: { example: TourExampleData }) {
  const [tab, setTab] = useState<"query" | "result">("query");

  return (
    <div className="tourPane" data-tab={tab}>
      <div className="tourTabs">
        {TABS.map(([value, label]) => (
          <button
            key={value}
            type="button"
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
        extensions={extensions}
        theme={theme}
        basicSetup={{
          lineNumbers: false,
          foldGutter: false,
          highlightActiveLine: false,
          highlightActiveLineGutter: false,
          highlightSelectionMatches: false,
          dropCursor: false,
          searchKeymap: false,
          lintKeymap: false,
        }}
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
