"use client";

import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";

import { setDiagnosticsEffect } from "@codemirror/lint";
import CodeMirror, { EditorView, Prec, keymap } from "@uiw/react-codemirror";

import { type EditorError, errorDiagnostics, errorMarking } from "@/lib/errorMarking";
import { type SourceHighlight, sourceHighlightEffect, sourceHighlighting } from "@/lib/sourceHighlight";
import { nql } from "@/lib/nqlLanguage";
import { type EditorTypes, typeHover } from "@/lib/typeHover";

interface Props {
  value: string;
  onChange: (value: string) => void;
  onRun: () => void;
  /** The last run's error, marked in the text until the next edit. */
  error: EditorError | null;
  /** Query text to highlight for the plan node in focus, until the next edit. */
  highlight: SourceHighlight | null;
  /** Expression types for hover, shown only while the text is the query they describe. */
  types: EditorTypes | null;
}

export default function Editor({ value, onChange, onRun, error, highlight, types }: Props) {
  // CodeMirror's default keymap binds Mod-Enter to insertBlankLine and handles
  // the key before it bubbles to React, so the run shortcut must live in the
  // editor's own keymap at highest precedence.
  const onRunRef = useRef(onRun);
  onRunRef.current = onRun;
  const typesRef = useRef(types);
  typesRef.current = types;
  const extensions = useMemo(
    () => [
      nql(),
      errorMarking,
      sourceHighlighting,
      Prec.highest(
        keymap.of([{ key: "Mod-Enter", run: () => { onRunRef.current(); return true; } }]),
      ),
      typeHover(() => typesRef.current),
    ],
    [],
  );

  const [view, setView] = useState<EditorView | null>(null);
  useEffect(() => {
    if (!view) return;
    const diagnostics = errorDiagnostics(error, view.state.doc.toString());
    view.dispatch({ effects: setDiagnosticsEffect.of(diagnostics) });
  }, [view, error]);
  useEffect(() => {
    if (!view) return;
    view.dispatch({ effects: sourceHighlightEffect(view, highlight) });
  }, [view, highlight]);

  const dark = usePrefersDark();

  return (
    <CodeMirror
      value={value}
      onChange={onChange}
      extensions={extensions}
      onCreateEditor={setView}
      // Syntax colours come from the --hl-* tokens in globals.css. The editor
      // chrome needs CodeMirror's dark flag in dark mode, so it switches here.
      theme={dark ? darkTheme : "light"}
      basicSetup={{
        lineNumbers: true,
        foldGutter: false,
        dropCursor: false,
        allowMultipleSelections: false,
        indentOnInput: false,
        // Mod-Shift-m would open the (unstyled) lint panel.
        lintKeymap: false,
      }}
      placeholder="customers"
      height="188px"
      style={{ fontSize: "0.82rem" }}
    />
  );
}

/** Dark editor chrome in the site's colour tokens (dark values in globals.css). */
const darkTheme = EditorView.theme(
  {
    "&": { color: "var(--ink)", backgroundColor: "var(--surface-3)" },
    ".cm-content": { caretColor: "var(--ink)" },
    ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--ink)" },
    "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection":
      { backgroundColor: "var(--blue-md)" },
    // Translucent, or it hides the selection layer drawn behind the text.
    ".cm-activeLine": { backgroundColor: "#ffffff08" },
    ".cm-gutters": { backgroundColor: "var(--surface-2)", color: "var(--ink-4)", border: "none", borderRight: "1px solid var(--line)" },
    ".cm-activeLineGutter": { backgroundColor: "var(--surface-3)", color: "var(--ink-2)" },
    "&.cm-focused .cm-matchingBracket": { backgroundColor: "var(--line-2)" },
    ".cm-searchMatch": { backgroundColor: "var(--blue-lt)", outline: "1px solid var(--blue-md)" },
    ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: "var(--blue-md)" },
    ".cm-selectionMatch": { backgroundColor: "var(--blue-lt)" },
    ".cm-placeholder": { color: "var(--ink-4)" },
    ".cm-panels": { backgroundColor: "var(--surface-2)", color: "var(--ink)" },
    ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--line)" },
    ".cm-panels.cm-panels-bottom": { borderTop: "1px solid var(--line)" },
    ".cm-textfield": { backgroundColor: "var(--surface)", color: "var(--ink)", border: "1px solid var(--line-2)" },
    ".cm-button": { backgroundImage: "none", backgroundColor: "var(--surface-3)", color: "var(--ink-2)", border: "1px solid var(--line-2)" },
    ".cm-tooltip": { backgroundColor: "var(--surface-2)", color: "var(--ink)", border: "1px solid var(--line)" },
  },
  { dark: true },
);

const DARK_QUERY = "(prefers-color-scheme: dark)";

export function usePrefersDark(): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const media = window.matchMedia(DARK_QUERY);
      media.addEventListener("change", onChange);
      return () => media.removeEventListener("change", onChange);
    },
    () => window.matchMedia(DARK_QUERY).matches,
    () => false,
  );
}
