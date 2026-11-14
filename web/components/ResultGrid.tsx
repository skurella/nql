"use client";

import { useLayoutEffect, useRef, useState, type ReactNode } from "react";

import type { SchemaDisplayNode } from "@/lib/types";

/*
 * PROTOTYPE: collapsing, folding, hiding and pinning.
 */

type Struct = { [key: string]: unknown };

function isStruct(value: unknown): value is Struct {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function fitsType(value: unknown, type: SchemaDisplayNode, axes = type.alignments.length): boolean {
  if (axes > 0) return Array.isArray(value) && value.every((item) => fitsType(item, type, axes - 1));
  if (type.type === "struct") {
    return (
      isStruct(value) &&
      (type.fields ?? []).every((field) => Object.hasOwn(value, field.name) && fitsType(value[field.name], field))
    );
  }
  return !Array.isArray(value) && !isStruct(value);
}

// --- View state ---

export interface ResultView {
  /** Column paths not shown. */
  hidden: Set<string>;
  /** Top-level column paths kept in place when scrolling sideways. */
  pinned: Set<string>;
  /** List or struct column paths shown as one summary cell. */
  folded: Set<string>;
  /** List instances shown in full. */
  expanded: Set<string>;
}

export const NESTED_LIMIT = 3;

export function emptyView(): ResultView {
  return { hidden: new Set(), pinned: new Set(), folded: new Set(), expanded: new Set() };
}

interface Ctx {
  view: ResultView;
  update: (change: (view: ResultView) => void) => void;
}

// --- Columns ---

type Col =
  | { kind: "scalar"; label: string; path: string; float: boolean }
  | { kind: "empty"; label: string; path: string }
  /** A folded list or struct column: one summary cell. */
  | { kind: "folded"; label: string; path: string; axes: number }
  | { kind: "record"; label: string; path: string; children: Col[] }
  | { kind: "list"; label: string; path: string; axes: number; children: Col[] | null; float: boolean };

function join(prefix: string, name: string) {
  return prefix ? `${prefix}.${name}` : name;
}

function columnOf(type: SchemaDisplayNode, label: string, path: string, view: ResultView, top = false): Col {
  const axes = type.alignments.length;
  const float = type.type === "float";
  if (!top && view.folded.has(path) && (axes > 0 || type.type === "struct")) return { kind: "folded", label, path, axes };
  if (type.type === "struct") {
    const fields = (type.fields ?? []).filter((field) => !view.hidden.has(join(path, field.name)));
    const children = fields.length > 0 ? fields.map((field) => columnOf(field, field.name, join(path, field.name), view)) : null;
    if (axes > 0) return { kind: "list", label, path, axes, children, float };
    return children ? { kind: "record", label, path, children } : { kind: "empty", label, path };
  }
  if (axes > 0) return { kind: "list", label, path, axes, children: null, float };
  return { kind: "scalar", label, path, float };
}

function width(col: Col): number {
  if (col.kind === "record") return widthOf(col.children);
  if (col.kind === "list") return col.axes - 1 + (col.children ? widthOf(col.children) : 1);
  return 1;
}

function widthOf(cols: Col[]): number {
  return cols.reduce((n, col) => n + width(col), 0);
}

function headerDepth(cols: Col[]): number {
  let depth = 0;
  for (const col of cols) {
    const children = col.kind === "record" || col.kind === "list" ? col.children : null;
    depth = Math.max(depth, children ? 1 + headerDepth(children) : 1);
  }
  return depth;
}

// --- Collapsing ---

/** The items of one list instance that are shown, and whether a control row follows. */
function shown(list: unknown[], key: string, nested: boolean, view: ResultView) {
  const long = nested && list.length > NESTED_LIMIT + 1;
  const open = view.expanded.has(key);
  return { items: long && !open ? list.slice(0, NESTED_LIMIT) : list, control: long };
}

// --- Layout ---

interface Cell {
  row: number;
  col: number;
  rowSpan: number;
  colSpan: number;
  className: string;
  content: ReactNode;
  stickyRow?: number;
}

class Layout {
  cells: Cell[] = [];

  constructor(
    private headerRows: number,
    private ctx: Ctx,
  ) {}

  measureRecord(record: Struct, cols: Col[], key: string): number {
    let height = 1;
    for (const col of cols) {
      const value = record[col.label];
      if (col.kind === "record") height = Math.max(height, this.measureRecord(value as Struct, col.children, key));
      if (col.kind === "list")
        height = Math.max(height, this.measureList(value as unknown[], col.axes, col.children, `${col.path}@${key}`, true));
    }
    return height;
  }

  measureList(list: unknown[], axes: number, children: Col[] | null, key: string, nested: boolean): number {
    if (list.length === 0) return 1;
    const { items, control } = shown(list, key, nested, this.ctx.view);
    let height = control ? 1 : 0;
    items.forEach((item, i) => {
      if (axes > 1) height += this.measureList(item as unknown[], axes - 1, children, `${key}/${i}`, true);
      else height += children ? this.measureRecord(item as Struct, children, `${key}/${i}`) : 1;
    });
    return height;
  }

  private add(line: number, col: number, rowSpan: number, colSpan: number, className: string, content: ReactNode) {
    this.cells.push({ row: this.headerRows + line, col, rowSpan, colSpan, className, content });
  }

  record(record: Struct, cols: Col[], col0: number, line: number, height: number, key: string) {
    let c = col0;
    for (const col of cols) {
      const value = record[col.label];
      if (col.kind === "record") this.record(value as Struct, col.children, c, line, height, key);
      else if (col.kind === "list")
        this.list(value as unknown[], col.axes, col.children, col.float, c, line, height, `${col.path}@${key}`, true);
      else if (col.kind === "folded") this.add(line, c, height, 1, "rgCell", <Summary value={value} axes={col.axes} />);
      else this.add(line, c, height, 1, "rgCell", <Value value={value} float={col.kind === "scalar" && col.float} />);
      c += width(col);
    }
  }

  list(
    list: unknown[],
    axes: number,
    children: Col[] | null,
    float: boolean,
    c: number,
    line: number,
    height: number,
    key: string,
    nested: boolean,
  ) {
    const w = axes - 1 + (children ? widthOf(children) : 1);
    if (list.length === 0) {
      this.add(line, c, height, w, "rgCell", <span className="rtMuted">empty</span>);
      return;
    }
    const { items, control } = shown(list, key, nested, this.ctx.view);
    let l = line;
    items.forEach((item, i) => {
      const itemKey = `${key}/${i}`;
      if (axes > 1) {
        const h = this.measureList(item as unknown[], axes - 1, children, itemKey, true);
        this.add(l, c, h, 1, "rgCell rgAxis", i + 1);
        this.list(item as unknown[], axes - 1, children, float, c + 1, l, h, itemKey, true);
        l += h;
      } else if (children) {
        const h = this.measureRecord(item as Struct, children, itemKey);
        this.record(item as Struct, children, c, l, h, itemKey);
        l += h;
      } else {
        this.add(l, c, 1, w, "rgCell", <Value value={item} float={float} />);
        l += 1;
      }
    });
    if (control) {
      const open = items.length === list.length;
      const { update } = this.ctx;
      this.add(
        l,
        c,
        1,
        w,
        "rgCell rgMoreCell",
        <button
          className="rgMore"
          aria-expanded={open}
          onClick={() => update((view) => (open ? view.expanded.delete(key) : view.expanded.add(key)))}
        >
          {open ? <>Show first {NESTED_LIMIT}</> : <>+{list.length - items.length} more</>}
        </button>,
      );
      l += 1;
    }
    if (l < line + height) this.add(l, c, line + height - l, w, "rgCell", null);
  }
}

function FoldToggle({ col, folded, ctx }: { col: { path: string; label: string }; folded: boolean; ctx: Ctx }) {
  return (
    <button
      className="rgFold"
      aria-expanded={!folded}
      aria-label={`${folded ? "Unfold" : "Fold"} ${col.label}`}
      onClick={() => ctx.update((view) => (folded ? view.folded.delete(col.path) : view.folded.add(col.path)))}
    >
      <span className="rgFoldIcon" aria-hidden="true">{folded ? <>&#9656;</> : <>&#9662;</>}</span>
      {col.label}
    </button>
  );
}

function headerCells(cols: Col[], col0: number, row: number, rows: number, out: Cell[], ctx: Ctx) {
  let c = col0;
  for (const col of cols) {
    const children = col.kind === "record" || col.kind === "list" ? col.children : null;
    if (children) {
      out.push({
        row,
        col: c,
        rowSpan: 1,
        colSpan: width(col),
        className: "rgHead",
        content: <FoldToggle col={col} folded={false} ctx={ctx} />,
        stickyRow: row,
      });
      let inner = c;
      if (col.kind === "list") {
        for (let k = 0; k < col.axes - 1; k++) {
          out.push({ row: row + 1, col: inner++, rowSpan: rows - row - 1, colSpan: 1, className: "rgHead", content: null, stickyRow: row + 1 });
        }
      }
      headerCells(children, inner, row + 1, rows, out, ctx);
    } else {
      const content = col.kind === "folded" ? <FoldToggle col={col} folded ctx={ctx} /> : col.label;
      out.push({ row, col: c, rowSpan: rows - row, colSpan: width(col), className: "rgHead", content, stickyRow: row });
    }
    c += width(col);
  }
}

function Grid({ list, col, ctx }: { list: unknown[]; col: Extract<Col, { kind: "list" }>; ctx: Ctx }) {
  // Pinned top-level columns move to the front.
  let children = col.children;
  let pinnedWidth = 0;
  if (children) {
    const pinned = children.filter((child) => ctx.view.pinned.has(child.path));
    children = [...pinned, ...children.filter((child) => !ctx.view.pinned.has(child.path))];
    if (pinned.length > 0) pinnedWidth = col.axes - 1 + widthOf(pinned);
  }
  const grid = { ...col, children };
  const headerRows = children ? headerDepth(children) : 0;
  const cells: Cell[] = [];
  if (children) {
    for (let k = 0; k < col.axes - 1; k++) {
      cells.push({ row: 0, col: k, rowSpan: headerRows, colSpan: 1, className: "rgHead", content: null, stickyRow: 0 });
    }
    headerCells(children, col.axes - 1, 0, headerRows, cells, ctx);
  }
  const layout = new Layout(headerRows, ctx);
  layout.list(list, col.axes, children, col.float, 0, 0, layout.measureList(list, col.axes, children, col.path, false), col.path, false);
  cells.push(...layout.cells);

  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || pinnedWidth === 0) return;
    const measure = () => {
      const tracks = getComputedStyle(el).gridTemplateColumns.split(" ").map(parseFloat);
      let left = 0;
      for (let k = 0; k < pinnedWidth; k++) {
        el.style.setProperty(`--rg-pin-${k}`, `${left}px`);
        left += tracks[k];
      }
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  });

  return (
    <div
      ref={ref}
      className="rgGrid"
      style={{
        gridTemplateColumns: `repeat(${width(grid)}, max-content)`,
        ...(headerRows > 0 ? { gridTemplateRows: `repeat(${headerRows}, var(--rg-head))` } : {}),
      }}
    >
      {cells.map((cell, i) => {
        const isHead = cell.stickyRow !== undefined;
        const pinned = cell.col < pinnedWidth;
        const lastPinned = pinned && cell.col + cell.colSpan === pinnedWidth;
        const stickTop = (rows: number) => `calc(var(--rg-head) * ${rows} - var(--pg-body-pad-top))`;
        return (
          <div
            key={i}
            className={
              cell.className + (isHead ? " rgSticky" : "") + (pinned ? " rgPinned" : "") + (lastPinned ? " rgPinnedEdge" : "")
            }
            style={{
              gridColumn: `${cell.col + 1} / span ${cell.colSpan}`,
              gridRow: `${cell.row + 1} / span ${cell.rowSpan}`,
              ...(isHead ? { top: stickTop(cell.stickyRow!) } : {}),
              ...(pinned ? { left: `calc(var(--rg-pin-${cell.col}, 0px) - var(--pg-body-pad-x))` } : {}),
            }}
          >
            {!isHead && cell.rowSpan > 1 && cell.content !== null ? (
              <div className="rgHold" style={{ top: stickTop(headerRows) }}>
                {cell.content}
              </div>
            ) : (
              cell.content
            )}
          </div>
        );
      })}
    </div>
  );
}

// --- Values ---

function Summary({ value, axes }: { value: unknown; axes: number }) {
  if (axes === 0) return <span className="rtMuted">{"{"}&hellip;{"}"}</span>;
  const n = (value as unknown[]).length;
  return <span className="rtMuted">{n === 0 ? "empty" : `${n} ${n === 1 ? "row" : "rows"}`}</span>;
}

function Value({ value, float = false, quote = false }: { value: unknown; float?: boolean; quote?: boolean }) {
  if (value === null || value === undefined) return <span className="rtNull">null</span>;
  if (isStruct(value)) return <span className="rtMuted">{"{}"}</span>;
  if (typeof value === "string") {
    if (value === "") return <span className="rtMuted">&quot;&quot;</span>;
    return <span className="rtText">{quote ? JSON.stringify(value) : value}</span>;
  }
  if (typeof value === "number") {
    return <span className="rtNum">{float && Number.isInteger(value) ? value.toFixed(1) : String(value)}</span>;
  }
  // An int with |n| >= 2^53 - 1, as Pyodide hands it over.
  if (typeof value === "bigint") return <span className="rtNum">{String(value)}</span>;
  if (typeof value === "boolean") return <span className="rtBool">{String(value)}</span>;
  return <span className="rtText">{String(value)}</span>;
}

function ValueView({ value, type, path, top, ctx }: { value: unknown; type: SchemaDisplayNode; path: string; top: boolean; ctx: Ctx }) {
  const col = columnOf(type, type.name, path, ctx.view, true);
  if (col.kind === "list") return <Grid list={value as unknown[]} col={col} ctx={ctx} />;
  if (col.kind === "record" || col.kind === "empty") {
    const record = value as Struct;
    return (
      <table className="rtTable">
        <tbody>
          {(type.fields ?? [])
            .filter((field) => !ctx.view.hidden.has(join(path, field.name)))
            .map((field) => (
              <tr key={field.name}>
                <th>{field.name}</th>
                <td>
                  <ValueView value={record[field.name]} type={field} path={join(path, field.name)} top={false} ctx={ctx} />
                </td>
              </tr>
            ))}
        </tbody>
      </table>
    );
  }
  return <Value value={value} float={col.kind === "scalar" && col.float} quote={top} />;
}

export default function ResultGrid({
  value,
  type,
  ...props
}: {
  value: unknown;
  type: SchemaDisplayNode;
  view?: ResultView;
  onViewChange?: (view: ResultView) => void;
}) {
  // Without an owner (the language tour), the view is local.
  const [localView, setLocalView] = useState(emptyView);
  const view = props.view ?? localView;
  const onViewChange = props.onViewChange ?? setLocalView;
  const ctx: Ctx = {
    view,
    update: (change) => {
      const next = {
        hidden: new Set(view.hidden),
        pinned: new Set(view.pinned),
        folded: new Set(view.folded),
        expanded: new Set(view.expanded),
      };
      change(next);
      onViewChange(next);
    },
  };
  return (
    <div className="rtRoot">
      <ValueView value={value} type={type} path="" top ctx={ctx} />
    </div>
  );
}

// --- Column menu ---

/** Whether the result has columns to choose from. */
export function hasColumns(type: SchemaDisplayNode): boolean {
  return type.type === "struct" && (type.fields?.length ?? 0) > 0;
}

export function ColumnMenu({
  type,
  view,
  onViewChange,
}: {
  type: SchemaDisplayNode;
  view: ResultView;
  onViewChange: (view: ResultView) => void;
}) {
  const update = (change: (view: ResultView) => void) => {
    const next = { ...view, hidden: new Set(view.hidden), pinned: new Set(view.pinned) };
    change(next);
    onViewChange(next);
  };
  // Pinning applies to the columns of a grid: fields of a top-level list of structs.
  const pinnable = type.alignments.length > 0;
  return (
    <div className="rgMenu">
      <ul className="rgMenuTree">
        {(type.fields ?? []).map((field) => (
          <MenuItem key={field.name} field={field} path={field.name} view={view} update={update} pinnable={pinnable} hiddenAbove={false} />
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
  pinnable,
  hiddenAbove,
}: {
  field: SchemaDisplayNode;
  path: string;
  view: ResultView;
  update: (change: (view: ResultView) => void) => void;
  pinnable: boolean;
  hiddenAbove: boolean;
}) {
  const hidden = view.hidden.has(path);
  const pinned = view.pinned.has(path);
  const fields = field.type === "struct" ? (field.fields ?? []) : [];
  return (
    <li>
      <div className={"rgMenuRow" + (hiddenAbove ? " rgMenuDim" : "")}>
        <label>
          <input
            type="checkbox"
            checked={!hidden}
            onChange={() => update((v) => (hidden ? v.hidden.delete(path) : v.hidden.add(path)))}
          />
          <span>{field.name}</span>
        </label>
        {pinnable ? (
          <button
            className={"rgPin" + (pinned ? " active" : "")}
            aria-pressed={pinned}
            aria-label={`Pin ${field.name}`}
            title={pinned ? "Unpin" : "Pin to the left"}
            onClick={() => update((v) => (pinned ? v.pinned.delete(path) : v.pinned.add(path)))}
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
              path={join(path, child.name)}
              view={view}
              update={update}
              pinnable={false}
              hiddenAbove={hiddenAbove || hidden}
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
