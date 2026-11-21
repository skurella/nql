import { type Diagnostic, diagnosticCount, lintGutter, linter, setDiagnosticsEffect } from "@codemirror/lint";
import {
  EditorState,
  EditorView,
  type Extension,
  activateHover,
  closeHoverTooltips,
} from "@uiw/react-codemirror";

import type { QueryError } from "@/lib/types";

/** A run's or check's error together with the query text it was reported for. */
export interface EditorError {
  query: string;
  error: QueryError;
}

/** Lint state without a lint source: diagnostics come from Run and from the
 * check while typing. Any edit clears them in the same transaction, so an
 * underline never sits on text that has changed since it was checked. */
export const errorMarking: Extension = [
  linter(null),
  lintGutter(),
  EditorState.transactionExtender.of((tr) =>
    tr.docChanged && diagnosticCount(tr.startState) > 0
      ? { effects: setDiagnosticsEffect.of([]) }
      : null,
  ),
  EditorView.domEventHandlers({ pointerup: showHoverOnTap }),
  EditorView.theme({
    ".cm-lintRange-error": {
      backgroundImage: "none",
      textDecorationLine: "underline",
      textDecorationStyle: "wavy",
      textDecorationColor: "var(--red)",
      textDecorationSkipInk: "none",
    },
    ".cm-lintPoint-error:after": { borderBottomColor: "var(--red)" },
    ".cm-diagnostic-error": { borderLeftColor: "var(--red)" },
    ".cm-lint-marker-error": {
      content: "none",
      boxSizing: "border-box",
      width: "0.7em",
      height: "0.7em",
      margin: "0.15em",
      borderRadius: "50%",
      background: "var(--red)",
    },
  }),
];

/** Hover popups don't reliably open on touch screens, so a tap opens the
 * ones at the tapped position (the error message, if the tap is on marked
 * text) until the next tap in the editor or an edit. The hit test is the one
 * CodeMirror uses for hover, so a tap on empty space opens nothing. */
function showHoverOnTap(event: PointerEvent, view: EditorView): boolean {
  if (event.pointerType !== "touch") return false;
  view.dispatch({ effects: closeHoverTooltips });
  const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
  const coords = pos === null ? null : view.coordsAtPos(pos);
  const slack = view.defaultCharacterWidth;
  const onText = coords !== null
    && event.clientY >= coords.top && event.clientY <= coords.bottom
    && event.clientX >= coords.left - slack && event.clientX <= coords.right + slack;
  if (pos === null || !coords || !onText) return false;
  const side = event.clientX < coords.left ? -1 : 1;
  activateHover(view, pos, side, { until: (tr) => tr.docChanged });
  return false;
}

// A line comment, as the grammar's COMMENT.
const COMMENT = /--[^\r\n]*/g;

/** Whether the check while typing marks `editorError`, with the caret at
 * code point `caret`. A parse error at the caret is left out: it usually
 * means the user has not finished typing there. So is one at a closing
 * bracket after the caret, as when the editor has auto-closed the bracket
 * being typed in. Only whitespace and comments may come between. A run
 * marks both. */
export function shownWhileTyping({ query, error }: EditorError, caret: number): boolean {
  if (error.kind !== "parse" || !error.span) return true;
  const points = [...query];
  const { start } = error.span;
  const between = start <= caret ? points.slice(start, caret) : points.slice(caret, start);
  const atClosingBracket = start > caret && ")]}".includes(points[start] ?? "");
  if (between.join("").replace(COMMENT, "").trim() !== "") return true;
  return start > caret && !atClosingBracket;
}

/** The error to mark in a document reading `doc` with the caret at code
 * point `caret`: the run's while the text is the query that ran, otherwise
 * the check's, unless the check while typing leaves it out. */
export function markedError(
  runError: EditorError | null,
  checkError: EditorError | null,
  doc: string,
  caret: number,
): EditorError | null {
  if (runError?.query === doc) return runError;
  return checkError && shownWhileTyping(checkError, caret) ? checkError : null;
}

/** The diagnostics to show for `error` in a document reading `doc`: none
 * when the error has no span or the document is no longer the query that
 * failed. */
export function errorDiagnostics(editorError: EditorError | null, doc: string): Diagnostic[] {
  if (!editorError || editorError.query !== doc) return [];
  const { kind, message, span } = editorError.error;
  if (!span) return [];
  const from = codePointToUtf16(doc, span.start);
  const to = Math.max(from, codePointToUtf16(doc, span.end));
  return [{ from, to, severity: "error", source: kind, message }];
}

/** Spans count code points (Python string offsets); CodeMirror positions
 * count UTF-16 code units, which differ after astral-plane characters. */
export function codePointToUtf16(text: string, offset: number): number {
  let units = 0;
  let points = 0;
  for (const char of text) {
    if (points >= offset) break;
    units += char.length;
    points += 1;
  }
  return units;
}
