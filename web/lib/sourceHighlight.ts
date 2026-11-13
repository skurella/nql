import {
  Decoration,
  type DecorationSet,
  EditorView,
  type Extension,
  StateEffect,
  StateField,
} from "@uiw/react-codemirror";

import { codePointToUtf16 } from "@/lib/errorMarking";
import type { SpanInfo } from "@/lib/types";

/** Query text to highlight, together with the query it refers to. */
export interface SourceHighlight {
  query: string;
  span: SpanInfo;
}

const setSourceHighlight = StateEffect.define<{ from: number; to: number } | null>();

const highlightMark = Decoration.mark({ class: "cm-sourceHighlight" });

/** One highlighted range, set from outside the editor (the plan graph) and
 * cleared by any edit, so it never sits on text that has changed since the run. */
export const sourceHighlighting: Extension = [
  StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      if (tr.docChanged) return Decoration.none;
      for (const effect of tr.effects) {
        if (effect.is(setSourceHighlight)) {
          const range = effect.value;
          value = range ? Decoration.set([highlightMark.range(range.from, range.to)]) : Decoration.none;
        }
      }
      return value;
    },
    provide: (field) => EditorView.decorations.from(field),
  }),
  EditorView.theme({
    ".cm-sourceHighlight": {
      backgroundColor: "color-mix(in srgb, var(--blue) 16%, transparent)",
      boxShadow: "inset 0 -2px var(--blue)",
    },
  }),
];

/** The effect that shows `highlight` in `view`, or clears it when there is
 * nothing to show or the editor no longer holds the query it refers to. */
export function sourceHighlightEffect(view: EditorView, highlight: SourceHighlight | null) {
  const doc = view.state.doc.toString();
  if (!highlight || doc !== highlight.query) return setSourceHighlight.of(null);
  const from = codePointToUtf16(doc, highlight.span.start);
  const to = codePointToUtf16(doc, highlight.span.end);
  return setSourceHighlight.of(from < to ? { from, to } : null);
}
