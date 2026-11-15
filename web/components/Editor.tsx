"use client";

import { useEffect, useId, useMemo, useRef, useState } from "react";

import { setDiagnosticsEffect } from "@codemirror/lint";
import CodeMirror, { EditorView, Prec, keymap } from "@uiw/react-codemirror";

import ResizeHandle from "@/components/ResizeHandle";
import { type EditorError, errorDiagnostics, errorMarking, markedError } from "@/lib/errorMarking";
import { type SourceHighlight, sourceHighlightEffect, sourceHighlighting } from "@/lib/sourceHighlight";
import { nql } from "@/lib/nqlLanguage";
import { type EditorTypes, typeHover } from "@/lib/typeHover";
import { utf16ToCodePoint } from "@/lib/typeSpans";
import { usePrefersDark } from "@/lib/usePrefersDark";

interface Props {
  value: string;
  onChange: (value: string) => void;
  onRun: () => void;
  /** The last run's error, marked while the text is the query that ran. */
  error: EditorError | null;
  /** The error the check while typing found, marked unless the run's is. */
  checkError: EditorError | null;
  /** Query text to highlight for the plan node in focus, until the next edit. */
  highlight: SourceHighlight | null;
  /** Expression types for hover, shown only while the text is the query they describe. */
  types: EditorTypes | null;
}

export default function Editor({ value, onChange, onRun, error, checkError, highlight, types }: Props) {
  // CodeMirror's default keymap binds Mod-Enter to insertBlankLine and handles
  // the key before it bubbles to React, so the run shortcut must live in the
  // editor's own keymap at highest precedence.
  const onRunRef = useRef(onRun);
  onRunRef.current = onRun;
  const typesRef = useRef(types);
  typesRef.current = types;
  const errorsRef = useRef({ error, checkError });
  errorsRef.current = { error, checkError };
  // The error last marked: a caret move only marks one that is not.
  const markedRef = useRef<EditorError | null>(null);
  const extensions = useMemo(
    () => [
      nql(),
      errorMarking,
      sourceHighlighting,
      Prec.highest(
        keymap.of([{ key: "Mod-Enter", run: () => { onRunRef.current(); return true; } }]),
      ),
      typeHover(() => typesRef.current),
      // Whether the check's error is left out depends on the caret: moving
      // away from an unfinished spot marks it. A move never unmarks one, or
      // tapping an error to read it could hide it.
      EditorView.updateListener.of((update) => {
        if (!update.selectionSet || update.docChanged) return;
        const view = update.view;
        queueMicrotask(() => mark(view, false));
      }),
    ],
    [],
  );

  const [view, setView] = useState<EditorView | null>(null);
  function mark(view: EditorView, always: boolean) {
    const doc = view.state.doc.toString();
    const caret = utf16ToCodePoint(doc, view.state.selection.main.head);
    const marked = markedError(errorsRef.current.error, errorsRef.current.checkError, doc, caret);
    // Setting diagnostics closes an open error tooltip, so not without need.
    if (!always && (marked === null || marked === markedRef.current)) return;
    markedRef.current = marked;
    view.dispatch({ effects: setDiagnosticsEffect.of(errorDiagnostics(marked, doc)) });
  }

  useEffect(() => {
    if (view) mark(view, true);
  }, [view, error, checkError]);
  useEffect(() => {
    if (!view) return;
    view.dispatch({ effects: sourceHighlightEffect(view, highlight) });
  }, [view, highlight]);

  const dark = usePrefersDark();
  // The height lives here, not in the playground, so a drag re-renders only the editor.
  const [height, setHeight] = useState(DEFAULT_HEIGHT);
  const frameRef = useRef<HTMLDivElement>(null);
  const frameId = useId();

  return (
    <>
      <div className="pgEditorFrame" id={frameId} ref={frameRef} style={{ height }}>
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
          // Fills the frame whose height the resize handle sets.
          height="100%"
          style={{ fontSize: "0.82rem", height: "100%" }}
        />
      </div>
      <ResizeHandle
        target={frameRef}
        targetId={frameId}
        label="Resize editor"
        height={height}
        min={MIN_HEIGHT}
        onResize={setHeight}
        onReset={() => setHeight(DEFAULT_HEIGHT)}
      />
    </>
  );
}

const DEFAULT_HEIGHT = 188;
/** About five lines. */
const MIN_HEIGHT = 100;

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
