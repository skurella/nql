import type { ReactNode } from "react";

import type { SchemaDisplayNode } from "@/lib/types";

/*
 * Renders a query result as one grid per table, under a single header shared
 * by every nesting level. Columns come from the result's type: a struct field
 * is a column group over its fields, and so is a list field, so
 * `orders.items.quantity` sits in the same column for every customer and
 * every order. Each nested list stacks its own rows inside its outer row; a
 * sibling list with fewer rows leaves a blank block. A list of lists gets a
 * narrow column per outer level, numbering its groups.
 */

type Struct = { [key: string]: unknown };

function isStruct(value: unknown): value is Struct {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Whether `value` has the shape `type` describes, so the grid can draw it. */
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

// --- Columns ---

type Col =
  | { kind: "scalar"; label: string; float: boolean }
  /** A struct with no fields, shown as `{}`. */
  | { kind: "empty"; label: string }
  | { kind: "record"; label: string; children: Col[] }
  /** `children` null: a list of scalars (or of `{}`), one value per row. */
  | { kind: "list"; label: string; axes: number; children: Col[] | null; float: boolean };

function columnOf(type: SchemaDisplayNode, label: string): Col {
  const axes = type.alignments.length;
  const float = type.type === "float";
  if (type.type === "struct") {
    const fields = type.fields ?? [];
    const children = fields.length > 0 ? fields.map((field) => columnOf(field, field.name)) : null;
    if (axes > 0) return { kind: "list", label, axes, children, float };
    return children ? { kind: "record", label, children } : { kind: "empty", label };
  }
  if (axes > 0) return { kind: "list", label, axes, children: null, float };
  return { kind: "scalar", label, float };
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

// --- Layout: every cell placed on one grid ---

interface Cell {
  row: number;
  col: number;
  rowSpan: number;
  colSpan: number;
  className: string;
  content: ReactNode;
  /** Header row this header cell sticks at. */
  stickyRow?: number;
}

function measureRecord(record: Struct, cols: Col[]): number {
  let height = 1;
  for (const col of cols) {
    const value = record[col.label];
    if (col.kind === "record") height = Math.max(height, measureRecord(value as Struct, col.children));
    if (col.kind === "list") height = Math.max(height, measureList(value as unknown[], col.axes, col.children));
  }
  return height;
}

function measureList(list: unknown[], axes: number, children: Col[] | null): number {
  if (list.length === 0) return 1;
  let height = 0;
  for (const item of list) {
    if (axes > 1) height += measureList(item as unknown[], axes - 1, children);
    else height += children ? measureRecord(item as Struct, children) : 1;
  }
  return height;
}

/** Places body cells; `line` counts body rows from 0. */
class Layout {
  cells: Cell[] = [];

  constructor(private headerRows: number) {}

  private add(line: number, col: number, rowSpan: number, colSpan: number, className: string, content: ReactNode) {
    this.cells.push({ row: this.headerRows + line, col, rowSpan, colSpan, className, content });
  }

  record(record: Struct, cols: Col[], col0: number, line: number, height: number) {
    let c = col0;
    for (const col of cols) {
      const value = record[col.label];
      if (col.kind === "record") this.record(value as Struct, col.children, c, line, height);
      else if (col.kind === "list") this.list(value as unknown[], col.axes, col.children, col.float, c, line, height);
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
    top = false,
  ) {
    const w = axes - 1 + (children ? widthOf(children) : 1);
    if (list.length === 0) {
      this.add(line, c, height, w, "rgCell", <span className="rtMuted">empty</span>);
      return;
    }
    let l = line;
    list.forEach((item, i) => {
      const first = this.cells.length;
      const start = l;
      if (axes > 1) {
        const h = measureList(item as unknown[], axes - 1, children);
        this.add(l, c, h, 1, "rgCell rgAxis", i + 1);
        this.list(item as unknown[], axes - 1, children, float, c + 1, l, h);
        l += h;
      } else if (children) {
        const h = measureRecord(item as Struct, children);
        this.record(item as Struct, children, c, l, h);
        l += h;
      } else {
        this.add(l, c, 1, w, "rgCell", <Value value={item} float={float} />);
        l += 1;
      }
      // A stronger rule separates the grid's top-level rows.
      if (top && i > 0) {
        for (const cell of this.cells.slice(first)) {
          if (cell.row === this.headerRows + start) cell.className += " rgRowStart";
        }
      }
    });
    // A sibling list with more rows makes this one shorter than its outer row.
    if (l < line + height) this.add(l, c, line + height - l, w, "rgCell", null);
  }
}

function headerCells(cols: Col[], col0: number, row: number, rows: number, out: Cell[]) {
  let c = col0;
  for (const col of cols) {
    const children = col.kind === "record" || col.kind === "list" ? col.children : null;
    if (children) {
      out.push({ row, col: c, rowSpan: 1, colSpan: width(col), className: "rgHead", content: col.label, stickyRow: row });
      let inner = c;
      if (col.kind === "list") {
        for (let k = 0; k < col.axes - 1; k++) {
          out.push({ row: row + 1, col: inner++, rowSpan: rows - row - 1, colSpan: 1, className: "rgHead", content: null, stickyRow: row + 1 });
        }
      }
      headerCells(children, inner, row + 1, rows, out);
    } else {
      out.push({ row, col: c, rowSpan: rows - row, colSpan: width(col), className: "rgHead", content: col.label, stickyRow: row });
    }
    c += width(col);
  }
}

/** One table. Its header rows and spanning values stick while the output panel scrolls. */
function Grid({ list, col }: { list: unknown[]; col: Extract<Col, { kind: "list" }> }) {
  const headerRows = col.children ? headerDepth(col.children) : 0;
  const cells: Cell[] = [];
  if (col.children) {
    for (let k = 0; k < col.axes - 1; k++) {
      cells.push({ row: 0, col: k, rowSpan: headerRows, colSpan: 1, className: "rgHead", content: null, stickyRow: 0 });
    }
    headerCells(col.children, col.axes - 1, 0, headerRows, cells);
  }
  const layout = new Layout(headerRows);
  layout.list(list, col.axes, col.children, col.float, 0, 0, measureList(list, col.axes, col.children), true);
  cells.push(...layout.cells);
  return (
    <div
      className="rgGrid"
      style={{
        gridTemplateColumns: `repeat(${width(col)}, max-content)`,
        ...(headerRows > 0 ? { gridTemplateRows: `repeat(${headerRows}, var(--rg-head))` } : {}),
      }}
    >
      {cells.map((cell, i) => {
        const isHead = cell.stickyRow !== undefined;
        // Sticky offsets count from inside the output panel body's top padding.
        const stickTop = (rows: number) => `calc(var(--rg-head) * ${rows} - var(--pg-body-pad-top))`;
        return (
          <div
            key={i}
            className={cell.className + (isHead ? " rgSticky" : "")}
            style={{
              gridColumn: `${cell.col + 1} / span ${cell.colSpan}`,
              gridRow: `${cell.row + 1} / span ${cell.rowSpan}`,
              ...(isHead ? { top: stickTop(cell.stickyRow!) } : {}),
            }}
          >
            {!isHead && cell.rowSpan > 1 && cell.content !== null ? (
              // Keeps a spanning value (a customer's name) in view below the
              // header while any of its rows are.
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

/** A value outside any grid: the whole result, or a field of a top-level struct. */
function ValueView({ value, type, top }: { value: unknown; type: SchemaDisplayNode; top: boolean }) {
  const col = columnOf(type, type.name);
  if (col.kind === "list") return <Grid list={value as unknown[]} col={col} />;
  if (col.kind === "record") {
    const record = value as Struct;
    return (
      <table className="rtTable">
        <tbody>
          {(type.fields ?? []).map((field) => (
            <tr key={field.name}>
              <th>{field.name}</th>
              <td>
                <ValueView value={record[field.name]} type={field} top={false} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    );
  }
  return <Value value={value} float={col.kind === "scalar" && col.float} quote={top} />;
}

/** `value` must fit `type` (see `fitsType`). */
export default function ResultGrid({ value, type }: { value: unknown; type: SchemaDisplayNode }) {
  return (
    <div className="rtRoot">
      <ValueView value={value} type={type} top />
    </div>
  );
}
