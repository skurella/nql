import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";

import {
  Decoration,
  EditorView,
  type Extension,
  type Tooltip,
  hoverTooltip,
} from "@uiw/react-codemirror";

import { SchemaTree, listBrackets } from "@/components/SchemaPanel";
import { codePointToUtf16 } from "@/lib/errorMarking";
import { typeAt, utf16ToCodePoint } from "@/lib/typeSpans";
import type { TypedSpan } from "@/lib/types";

/** What hover needs of a typed span: its range and its type as a tree. */
export type HoverSpan = Pick<TypedSpan, "start" | "end" | "type_tree">;

/** Expression types together with the query text they were computed for. */
export interface EditorTypes {
  query: string;
  spans: HoverSpan[];
}

interface TypeTooltip extends Tooltip {
  /** The whole node the tooltip describes, in editor positions; tinted while open. */
  node: { from: number; to: number };
}

/** The type as the schema panel shows it: the root's type, then its fields. */
function TypeTip({ span }: { span: HoverSpan }) {
  const tree = span.type_tree;
  return (
    <>
      <div className="cm-typeTipHead">{listBrackets(tree)}</div>
      {tree.fields ? <SchemaTree nodes={tree.fields} /> : null}
    </>
  );
}

const nodeMark = Decoration.mark({ class: "cm-typeRange" });

/** Hover tooltip with the inferred type of the expression under the pointer.
 * Shows nothing once the text differs from the query the types were
 * computed for. */
export function typeHover(getTypes: () => EditorTypes | null): Extension {
  const hover = hoverTooltip(
    (view, pos, side): TypeTooltip | null => {
      const types = getTypes();
      const doc = view.state.doc.toString();
      if (!types || doc !== types.query) return null;
      // The hovered character: before `pos` when the pointer is left of it.
      const at = side < 0 ? pos - 1 : pos;
      if (at < 0 || doc[at] === "\n") return null;
      const found = typeAt(types.spans, utf16ToCodePoint(doc, pos) - (side < 0 ? 1 : 0));
      if (!found) return null;
      const span = found.node;
      return {
        pos: codePointToUtf16(doc, found.from),
        end: codePointToUtf16(doc, found.to),
        above: true,
        node: { from: codePointToUtf16(doc, span.start), to: codePointToUtf16(doc, span.end) },
        create() {
          const dom = document.createElement("div");
          dom.className = "cm-typeTip";
          const root = createRoot(dom);
          // Render now, so CodeMirror positions the tooltip at its real size.
          flushSync(() => root.render(<TypeTip span={span} />));
          // Unmount after CodeMirror's update, not during it.
          return { dom, destroy: () => void queueMicrotask(() => root.unmount()) };
        },
      };
    },
    // Edits close it; a selection change (a click, or the caret a tap
    // places after opening it) does not.
    { hideOn: (tr) => tr.docChanged },
  );
  const highlight = EditorView.decorations.compute([hover.active], (state) =>
    Decoration.set(
      state
        .field(hover.active)
        .filter((tooltip): tooltip is TypeTooltip => "node" in tooltip)
        .map((tooltip) => nodeMark.range(tooltip.node.from, tooltip.node.to)),
      true,
    ),
  );
  return [
    hover,
    highlight,
    EditorView.theme({
      // Translucent, or it hides the selection layer drawn behind the text.
      ".cm-typeRange": { backgroundColor: "color-mix(in srgb, var(--blue) 16%, transparent)" },
      ".cm-typeTip": {
        padding: "0.35rem 0.55rem",
        maxWidth: "min(30rem, 90vw)",
        maxHeight: "min(28rem, 70vh)",
        overflow: "auto",
      },
      ".cm-typeTip .pgSchemaTree": { minWidth: "14rem" },
      ".cm-typeTipHead": {
        fontFamily: "var(--mono)",
        fontSize: "0.75rem",
        color: "var(--ink-3)",
        marginBottom: "0.2rem",
      },
    }),
  ];
}
