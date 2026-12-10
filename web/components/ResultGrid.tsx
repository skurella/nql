"use client";

import { useLayoutEffect, useRef, useState, type CSSProperties, type MouseEvent } from "react";

import {
  COLLAPSE_LIMIT,
  columnOf,
  emptyView,
  joinPath,
  layoutGrid,
  visibleFields,
  type Col,
  type Content,
  type ResultView,
} from "@/lib/resultLayout";
import type { SchemaDisplayNode } from "@/lib/types";

/** Applies a change to a copy of the view. */
type Update = (change: (view: ResultView) => void) => void;

function copyView(view: ResultView): ResultView {
  return {
    hidden: new Set(view.hidden),
    pinned: new Set(view.pinned),
    folded: new Set(view.folded),
    expanded: new Set(view.expanded),
  };
}

function toggle(set: Set<string>, item: string) {
  if (set.has(item)) set.delete(item);
  else set.add(item);
}

// --- Grid ---

/** The nearest ancestor that scrolls sideways, or the document. */
function sidewaysScroller(element: HTMLElement): HTMLElement | Window {
  for (let el = element.parentElement; el; el = el.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(el).overflowX)) return el;
  }
  return window;
}

/** One table. Its header rows, spanning values and pinned columns stick while the output panel scrolls. */
function Grid({ list, col, view, update }: { list: unknown[]; col: Extract<Col, { kind: "list" }>; view: ResultView; update: Update }) {
  const { columns, headerRows, pinned, cells } = layoutGrid(list, col, view);
  // Adjacent pinned columns form a run, which sticks as one.
  const run: number[] = [];
  pinned.forEach((p, c) => (run[c] = !p ? -1 : c > 0 && pinned[c - 1] ? run[c - 1] : c));

  // A pinned column sticks at the summed widths of the pinned columns before
  // it. A run that is stuck, rather than in its own place, casts a shadow.
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const grid = ref.current;
    if (!grid || !pinned.includes(true)) return;
    let starts: number[] = [];
    const shadows = () => {
      const style = getComputedStyle(grid);
      const origin = grid.getBoundingClientRect().left + grid.clientLeft + parseFloat(style.paddingLeft);
      for (const [c, start] of starts.entries()) {
        if (run[c] !== c) continue;
        const cell = grid.querySelector<HTMLElement>(`[data-pin-col="${c}"]`);
        const stuck = cell !== null && cell.getBoundingClientRect().left > origin + start + 0.5;
        grid.style.setProperty(`--rg-edge-${c}`, stuck ? "2px 0 0 var(--line-2)" : "none");
        grid.style.setProperty(`--rg-stuck-${c}`, stuck ? "visible" : "hidden");
      }
    };
    const measure = () => {
      const tracks = getComputedStyle(grid).gridTemplateColumns.split(" ").map(parseFloat);
      let left = 0;
      let start = 0;
      starts = [];
      tracks.forEach((w, c) => {
        if (pinned[c]) {
          grid.style.setProperty(`--rg-pin-${c}`, `${left}px`);
          left += w;
        }
        starts[c] = start;
        start += w;
      });
      shadows();
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(grid);
    const scroller = sidewaysScroller(grid);
    scroller.addEventListener("scroll", shadows, { passive: true });
    return () => {
      observer.disconnect();
      scroller.removeEventListener("scroll", shadows);
    };
  });

  // Sticky offsets count from inside the output panel body's padding.
  const stickTop = (rows: number) => `calc(var(--rg-head) * ${rows} - var(--pg-body-pad-top, 0px))`;
  return (
    <div
      ref={ref}
      className="rgGrid"
      style={
        {
          gridTemplateColumns: `repeat(${columns}, max-content)`,
          // Keeps a "Show first 3" scrolled into view clear of the sticky header.
          "--rg-head-rows": headerRows,
          ...(headerRows > 0 ? { gridTemplateRows: `repeat(${headerRows}, var(--rg-head))` } : {}),
        } as CSSProperties
      }
    >
      {cells.map((cell) => {
        const isHead = cell.stickyRow !== undefined;
        const last = cell.col + cell.colSpan - 1;
        // No cell crosses a pinned edge (see `GridLayout.pinned`).
        const isPinned = pinned[cell.col];
        const runEnd = isPinned && (last + 1 === columns || !pinned[last + 1]);
        const className =
          (isHead ? "rgHead rgSticky" : "rgCell") +
          (cell.content.kind === "number" ? " rgLevel" : "") +
          (cell.content.kind === "more" ? " rgMoreCell" : "") +
          (cell.joined ? " rgJoined" : "") +
          (isPinned ? " rgPinned" : "");
        let content = <CellContent content={cell.content} update={update} />;
        if (cell.whenStuck) {
          // Shown only while stuck, and never widens its column.
          content = (
            <div className="rgSpill" style={{ visibility: `var(--rg-stuck-${run[cell.col]}, hidden)` as "hidden" }}>
              {content}
            </div>
          );
        }
        return (
          <div
            key={cell.key}
            className={className}
            data-pin-col={isPinned ? cell.col : undefined}
            style={{
              gridColumn: `${cell.col + 1} / span ${cell.colSpan}`,
              gridRow: `${cell.row + 1} / span ${cell.rowSpan}`,
              ...(isHead ? { top: stickTop(cell.stickyRow!) } : {}),
              ...(isPinned ? { left: `calc(var(--rg-pin-${cell.col}) - var(--pg-body-pad-x, 0px))` } : {}),
              ...(runEnd ? { boxShadow: `var(--rg-edge-${run[cell.col]}, none)` } : {}),
            }}
          >
            {!isHead && cell.rowSpan > 1 && cell.content.kind !== "blank" ? (
              // Keeps a spanning value (a customer's name) in view below the
              // header while any of its rows are.
              <div className="rgHold" style={{ top: stickTop(headerRows) }}>
                {content}
              </div>
            ) : (
              content
            )}
          </div>
        );
      })}
    </div>
  );
}

function CellContent({ content, update }: { content: Content; update: Update }) {
  switch (content.kind) {
    case "value":
      return <Value value={content.value} float={content.float} />;
    case "emptyList":
      return <span className="rtMuted">empty</span>;
    case "summary":
      return <Summary value={content.value} levels={content.levels} />;
    case "number":
      return <>{content.n}</>;
    case "blank":
      return null;
    case "head": {
      const { label, path, fold } = content;
      if (fold === null) return <>{label}</>;
      return (
        <button
          className="rgFold"
          aria-expanded={fold === "open"}
          title={fold === "open" ? "Fold" : "Unfold"}
          onClick={() => update((view) => toggle(view.folded, path))}
        >
          <span className="pgCaret rgFoldIcon" aria-hidden="true">
            {fold === "open" ? <>&#9662;</> : <>&#9656;</>}
          </span>
          {label}
        </button>
      );
    }
    case "more": {
      const { list, label, more, open } = content;
      const onClick = (event: MouseEvent<HTMLButtonElement>) => {
        const button = event.currentTarget;
        update((view) => toggle(view.expanded, list));
        // Collapsing removes rows above the button; keep it in view.
        if (open) requestAnimationFrame(() => button.scrollIntoView({ block: "nearest" }));
      };
      return (
        <button
          className="rgMore"
          aria-expanded={open}
          aria-label={open ? `Show first ${COLLAPSE_LIMIT} of ${label}` : `${more} more of ${label}`}
          onClick={onClick}
        >
          {open ? <>Show first {COLLAPSE_LIMIT}</> : <>+{more} more</>}
        </button>
      );
    }
  }
}

// --- Values ---

/** A folded column's cell: the list's length, or `{...}` for a struct. */
function Summary({ value, levels }: { value: unknown; levels: number }) {
  if (levels === 0) return <span className="rtMuted">{"{"}&hellip;{"}"}</span>;
  const n = (value as unknown[]).length;
  return <span className="rtMuted">{n === 0 ? "empty" : n === 1 ? "1 row" : `${n} rows`}</span>;
}

function Value({ value, float = false, quote = false }: { value: unknown; float?: boolean; quote?: boolean }) {
  if (value === null || value === undefined) return <span className="rtNull">null</span>;
  if (typeof value === "object" && !Array.isArray(value)) return <span className="rtMuted">{"{}"}</span>;
  if (typeof value === "string") {
    if (value === "") return <span className="rtMuted">&quot;&quot;</span>;
    return <span className="rtText">{quote ? JSON.stringify(value) : value}</span>;
  }
  if (typeof value === "number") {
    return <span className="rtNum">{float && Number.isInteger(value) ? value.toFixed(1) : String(value)}</span>;
  }
  // An int with |n| >= 2^53, as the compiler hands it over (a bigint).
  if (typeof value === "bigint") return <span className="rtNum">{String(value)}</span>;
  if (typeof value === "boolean") return <span className="rtBool">{String(value)}</span>;
  return <span className="rtText">{String(value)}</span>;
}

/** A value outside any grid: the whole result (`path` ""), or a field of a top-level struct. */
function ValueView({ value, type, path, view, update }: { value: unknown; type: SchemaDisplayNode; path: string; view: ResultView; update: Update }) {
  if (value === null) return <Value value={null} />;
  const col = columnOf(type, type.name, path, view, true);
  if (col === null) return <span className="rtMuted">All columns hidden</span>;
  if (col.kind === "list") return <Grid list={value as unknown[]} col={col} view={view} update={update} />;
  if (col.kind === "record") {
    const record = value as { [key: string]: unknown };
    return (
      <table className="rtTable">
        <tbody>
          {visibleFields(type, path, view).map((field) => (
            <tr key={field.name}>
              <th>{field.name}</th>
              <td>
                <ValueView value={record[field.name]} type={field} path={joinPath(path, field.name)} view={view} update={update} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    );
  }
  return <Value value={value} float={col.kind === "scalar" && col.float} quote={path === ""} />;
}

/**
 * `value` must fit `type` (see `fitsType`). The view is the owner's when
 * given (the playground keeps it across runs), otherwise local (the tour).
 */
export default function ResultGrid({
  value,
  type,
  view: ownerView,
  onViewChange,
}: {
  value: unknown;
  type: SchemaDisplayNode;
  view?: ResultView;
  onViewChange?: (view: ResultView) => void;
}) {
  const [localView, setLocalView] = useState(emptyView);
  const view = ownerView ?? localView;
  const update: Update = (change) => {
    const next = copyView(view);
    change(next);
    (onViewChange ?? setLocalView)(next);
  };
  return (
    <div className="rtRoot">
      <ValueView value={value} type={type} path="" view={view} update={update} />
    </div>
  );
}

// --- Column menu ---

/** Whether a result of `type` has columns to choose from. */
export function hasColumns(type: SchemaDisplayNode): boolean {
  return type.type === "struct" && (type.fields?.length ?? 0) > 0;
}

/** Shows, hides and pins columns at any depth. */
export function ColumnMenu({
  id,
  type,
  view,
  onViewChange,
}: {
  id: string;
  type: SchemaDisplayNode;
  view: ResultView;
  onViewChange: (view: ResultView) => void;
}) {
  const update: Update = (change) => {
    const next = copyView(view);
    change(next);
    onViewChange(next);
  };
  return (
    <div className="rgMenu" id={id}>
      <ul className="rgMenuTree" aria-label="Columns">
        {(type.fields ?? []).map((field) => (
          <MenuItem
            key={field.name}
            field={field}
            path={field.name}
            view={view}
            update={update}
            canPin={type.axes.length > 0}
            hiddenAbove={false}
            pinnedAbove={false}
            foldedAbove={false}
          />
        ))}
      </ul>
      {view.hidden.size > 0 ? (
        <button className="rgMenuReset" onClick={() => update((v) => v.hidden.clear())}>
          Show all columns
        </button>
      ) : null}
    </div>
  );
}

function MenuItem({
  field,
  path,
  view,
  update,
  canPin,
  hiddenAbove,
  pinnedAbove,
  foldedAbove,
}: {
  field: SchemaDisplayNode;
  path: string;
  view: ResultView;
  update: Update;
  /** Whether the column is in a grid (under a list), where pinning applies. */
  canPin: boolean;
  /** Whether an enclosing column is hidden, which hides this one too. */
  hiddenAbove: boolean;
  /** Whether an enclosing column is pinned, which pins this one too. */
  pinnedAbove: boolean;
  /** Whether an enclosing column is folded, so this one has no column of its own
   * and its hide state has no effect until the column is unfolded. */
  foldedAbove: boolean;
}) {
  const hidden = view.hidden.has(path);
  const pinned = view.pinned.has(path);
  const fields = field.type === "struct" ? (field.fields ?? []) : [];
  return (
    <li>
      <div className={"rgMenuRow" + (hiddenAbove || foldedAbove ? " rgMenuDim" : "")}>
        <label>
          <input
            type="checkbox"
            checked={!hidden}
            // Under a hidden column this one is hidden too, whatever its own box says.
            disabled={hiddenAbove}
            onChange={() => update((v) => toggle(v.hidden, path))}
          />
          {field.name}
        </label>
        {canPin ? (
          <button
            className={"rgPin" + (pinned || pinnedAbove ? " active" : "")}
            aria-pressed={pinned || pinnedAbove}
            // Under a pinned column this one is pinned too, whatever its own button says.
            disabled={hidden || hiddenAbove || pinnedAbove || foldedAbove}
            aria-label={`Pin ${field.name}`}
            title={pinned ? "Unpin" : "Keep in view when scrolling sideways"}
            onClick={() => update((v) => toggle(v.pinned, path))}
          >
            <PinIcon />
          </button>
        ) : null}
      </div>
      {fields.length > 0 ? (
        <ul>
          {fields.map((child) => (
            <MenuItem
              key={child.name}
              field={child}
              path={joinPath(path, child.name)}
              view={view}
              update={update}
              canPin={canPin || field.axes.length > 0}
              hiddenAbove={hiddenAbove || hidden}
              pinnedAbove={pinnedAbove || pinned}
              foldedAbove={foldedAbove || view.folded.has(path)}
            />
          ))}
        </ul>
      ) : null}
    </li>
  );
}

function PinIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <path d="M9.8 1.2a.75.75 0 0 1 1.06 0l3.94 3.94a.75.75 0 0 1 0 1.06l-1.6 1.6a.75.75 0 0 1-.6.22l-1.47-.13-2.3 2.3.3 2.6a.75.75 0 0 1-.21.62l-.8.8a.75.75 0 0 1-1.06 0L4.8 11.8l-2.97 2.97a.75.75 0 1 1-1.06-1.06L3.74 10.7.97 7.94a.75.75 0 0 1 0-1.06l.8-.8a.75.75 0 0 1 .62-.21l2.6.3 2.3-2.3-.13-1.47a.75.75 0 0 1 .22-.6l1.6-1.6Z" />
    </svg>
  );
}
