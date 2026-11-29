import type { SchemaDisplayNode } from "@/lib/types";

/*
 * Lays out a query result as one grid per table, under a single header shared
 * by every nesting level. Columns come from the result's type: a struct field
 * is a column group over its fields, and so is a list field, so
 * `orders.items.quantity` sits in the same column for every customer and
 * every order. Each nested list stacks its own rows inside its outer row; a
 * sibling list with fewer rows leaves a blank block. A list of lists gets a
 * narrow column per outer level, numbering its elements.
 *
 * What is shown follows a `ResultView`: hidden columns, folded columns (one
 * summary cell per row), pinned columns (kept in view when scrolling
 * sideways), and the nested lists shown in full rather than collapsed to their
 * first few elements.
 *
 * A column is identified by its path, the dotted field names from the result
 * root (`orders.items.price`). One nested list is identified by its column
 * path and the indices of its enclosing elements in the full lists:
 * `orders.items@0/1` is the items of the first customer's second order.
 */

type Struct = { [key: string]: unknown };

function isStruct(value: unknown): value is Struct {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Whether `value` has the shape `type` describes, so the grid can draw it. */
export function fitsType(value: unknown, type: SchemaDisplayNode, levels = type.axes.length): boolean {
  // Null fits where the list at this level, or past the lists the element, is optional.
  if (value === null) return levels > 0 ? type.axes[type.axes.length - levels].optional : type.optional;
  if (levels > 0) return Array.isArray(value) && value.every((item) => fitsType(item, type, levels - 1));
  if (type.type === "struct") {
    return (
      isStruct(value) &&
      (type.fields ?? []).every((field) => Object.hasOwn(value, field.name) && fitsType(value[field.name], field))
    );
  }
  return value !== undefined && !Array.isArray(value) && !isStruct(value);
}

// --- View ---

export interface ResultView {
  /** Paths of columns not shown, with everything under them. */
  hidden: Set<string>;
  /** Paths of columns kept in view when scrolling sideways, with everything under them. */
  pinned: Set<string>;
  /** Paths of list or struct columns shown as one summary cell per row. */
  folded: Set<string>;
  /** Nested lists shown in full (see the file comment for how one is named). */
  expanded: Set<string>;
}

export function emptyView(): ResultView {
  return { hidden: new Set(), pinned: new Set(), folded: new Set(), expanded: new Set() };
}

/** A nested list longer than `COLLAPSE_LIMIT + 1` shows its first `COLLAPSE_LIMIT` elements. */
export const COLLAPSE_LIMIT = 3;

export function joinPath(prefix: string, name: string): string {
  return prefix ? `${prefix}.${name}` : name;
}

/**
 * Identifies the shape of a result type for keeping a view across runs: field
 * names, base types and the number of levels, but not alignment names, which
 * the formatter hands out by first use and can change with unrelated edits.
 */
export function viewKey(type: SchemaDisplayNode): string {
  return JSON.stringify(type, (key, value) => (key === "alignment" ? undefined : value));
}

// --- Columns ---

export type Col =
  | { kind: "scalar"; label: string; path: string; float: boolean }
  /** A struct with no fields, shown as `{}`. */
  | { kind: "empty"; label: string; path: string }
  /** A folded list or struct column: one summary cell per row. */
  | { kind: "folded"; label: string; path: string; levels: number }
  | { kind: "record"; label: string; path: string; children: Col[] }
  /** `children` null: a list of scalars (or of `{}`), one value per row. */
  | { kind: "list"; label: string; path: string; levels: number; children: Col[] | null; float: boolean };

/** The column for `type` under `view`; null when it is hidden, or all its fields are. */
export function columnOf(type: SchemaDisplayNode, label: string, path: string, view: ResultView, root = false): Col | null {
  if (!root && view.hidden.has(path)) return null;
  const levels = type.axes.length;
  const float = type.type === "float";
  const isGroup = levels > 0 || type.type === "struct";
  if (!root && isGroup && view.folded.has(path)) return { kind: "folded", label, path, levels };
  if (type.type === "struct") {
    const fields = type.fields ?? [];
    const children = fields
      .map((field) => columnOf(field, field.name, joinPath(path, field.name), view))
      .filter((col): col is Col => col !== null);
    if (fields.length > 0 && children.length === 0) return null;
    if (levels > 0) return { kind: "list", label, path, levels, children: children.length > 0 ? children : null, float };
    return children.length > 0 ? { kind: "record", label, path, children } : { kind: "empty", label, path };
  }
  if (levels > 0) return { kind: "list", label, path, levels, children: null, float };
  return { kind: "scalar", label, path, float };
}

/** The fields of a struct-typed `type` at `path` that have a visible column. */
export function visibleFields(type: SchemaDisplayNode, path: string, view: ResultView): SchemaDisplayNode[] {
  return (type.fields ?? []).filter((field) => columnOf(field, field.name, joinPath(path, field.name), view) !== null);
}

/** The number of leaves of the column menu in `type`: fields without fields of their own, or 1 when `type` is one. */
function leafCount(type: SchemaDisplayNode): number {
  const fields = type.fields ?? [];
  return fields.length > 0 ? fields.reduce((sum, field) => sum + leafCount(field), 0) : 1;
}

/** The number of leaves of the column menu that `view` hides, themselves or under a hidden column. */
export function hiddenLeafCount(type: SchemaDisplayNode, view: ResultView, path = ""): number {
  if (path && view.hidden.has(path)) return leafCount(type);
  return (type.fields ?? []).reduce((sum, field) => sum + hiddenLeafCount(field, view, joinPath(path, field.name)), 0);
}

/**
 * The view for a new result: `saved` while the result has its shape, without
 * the expanded lists if the result itself is new; otherwise an empty view.
 */
export function viewFor(saved: { shape: string; result: unknown; view: ResultView } | null, shape: string, result: unknown): ResultView {
  if (saved?.shape !== shape) return emptyView();
  if (saved.result !== result) return { ...saved.view, expanded: new Set() };
  return saved.view;
}

export function width(col: Col): number {
  if (col.kind === "record") return widthOf(col.children);
  if (col.kind === "list") return col.levels - 1 + (col.children ? widthOf(col.children) : 1);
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

// --- Cells ---

export type Content =
  | { kind: "value"; value: unknown; float: boolean }
  | { kind: "emptyList" }
  /** A folded column's cell: a count for a list, `{...}` for a struct. */
  | { kind: "summary"; value: unknown; levels: number }
  /** The control under a long nested list of column `label`: "+N more", or "Show first N" once expanded. */
  | { kind: "more"; list: string; label: string; more: number; open: boolean }
  /** An element number in a level column. */
  | { kind: "number"; n: number }
  /** A header; `fold` is set on list and struct columns. */
  | { kind: "head"; label: string; path: string; fold: "open" | "folded" | null }
  | { kind: "blank" };

export interface Cell {
  /** Unique within a grid and stable across views, so React keeps focus on a clicked control. */
  key: string;
  row: number;
  col: number;
  rowSpan: number;
  colSpan: number;
  content: Content;
  /** Header row this header cell sticks at; absent on body cells. */
  stickyRow?: number;
  /** Set on all but the last piece of a cell split at the edge of pinned columns. */
  joined?: boolean;
  /**
   * Set on a pinned piece of a split header that repeats the header's label,
   * to be shown only while its pinned columns are stuck: the first piece,
   * which has the label in place, has scrolled away by then.
   */
  whenStuck?: boolean;
}

export interface GridLayout {
  columns: number;
  headerRows: number;
  /** Per column, whether it is pinned. A cell is pinned when its columns are: none crosses a pinned edge. */
  pinned: boolean[];
  cells: Cell[];
}

/** Places body cells; `line` counts body rows from 0. Each method returns the height it used. */
class Layout {
  cells: Cell[] = [];
  private headerRows: number;
  private view: ResultView;

  constructor(headerRows: number, view: ResultView) {
    this.headerRows = headerRows;
    this.view = view;
  }

  private add(key: string, line: number, col: number, rowSpan: number, colSpan: number, content: Content) {
    this.cells.push({ key, row: this.headerRows + line, col, rowSpan, colSpan, content });
  }

  /** One element of a list of structs; `at` is its indices in the enclosing lists, `/0/1`. */
  record(record: Struct, cols: Col[], c0: number, line: number, at: string): number {
    // Fields of nested structs share the element's rows, so flatten them.
    const slots: { col: Col; value: unknown; c: number }[] = [];
    const flatten = (rec: Struct, cs: Col[], c: number) => {
      for (const col of cs) {
        const value = rec[col.label];
        // A null struct is one null cell across its fields' columns.
        if (col.kind === "record" && value !== null) flatten(value as Struct, col.children, c);
        else slots.push({ col, value, c });
        c += width(col);
      }
    };
    flatten(record, cols, c0);

    const spanning: Cell[] = [];
    const lists: { col: Col; c: number; height: number }[] = [];
    let height = 1;
    for (const { col, value, c } of slots) {
      if (value === null) {
        this.add(`${col.path}@${at}`, line, c, 1, width(col), { kind: "value", value: null, float: false });
        spanning.push(this.cells[this.cells.length - 1]);
      } else if (col.kind === "list") {
        const h = this.list(value as unknown[], col, c, line, at, true);
        lists.push({ col, c, height: h });
        height = Math.max(height, h);
      } else {
        const content: Content =
          col.kind === "folded"
            ? { kind: "summary", value, levels: col.levels }
            : { kind: "value", value, float: col.kind === "scalar" && col.float };
        this.add(`${col.path}@${at}`, line, c, 1, 1, content);
        spanning.push(this.cells[this.cells.length - 1]);
      }
    }
    for (const cell of spanning) cell.rowSpan = height;
    // A sibling list with more rows leaves this one shorter than the element.
    for (const { col, c, height: h } of lists) {
      if (h < height) this.add(`${col.path}@${at}:fill`, line + h, c, height - h, width(col), { kind: "blank" });
    }
    return height;
  }

  /**
   * One list of `col`, `levels` deep, within the enclosing elements `at`.
   * `nested` is false for a grid's outermost list, which never collapses.
   */
  list(list: unknown[], col: Extract<Col, { kind: "list" }>, c: number, line: number, at: string, nested: boolean, levels = col.levels): number {
    const key = `${col.path}@${at}`;
    const w = levels - 1 + (col.children ? widthOf(col.children) : 1);
    if (list.length === 0) {
      this.add(`${key}:empty`, line, c, 1, w, { kind: "emptyList" });
      return 1;
    }
    const long = nested && list.length > COLLAPSE_LIMIT + 1;
    const open = this.view.expanded.has(key);
    const items = long && !open ? list.slice(0, COLLAPSE_LIMIT) : list;
    let l = line;
    items.forEach((item, i) => {
      const itemAt = `${at}/${i}`;
      if (item === null) {
        // A null inner list or element: one null cell across the columns.
        if (levels > 1) this.add(`${col.path}@${itemAt}:n`, l, c, 1, 1, { kind: "number", n: i + 1 });
        const inner = levels > 1 ? c + 1 : c;
        this.add(`${col.path}@${itemAt}`, l, inner, 1, levels > 1 ? w - 1 : w, { kind: "value", value: null, float: false });
        l += 1;
      } else if (levels > 1) {
        const h = this.list(item as unknown[], col, c + 1, l, itemAt, true, levels - 1);
        this.add(`${col.path}@${itemAt}:n`, l, c, h, 1, { kind: "number", n: i + 1 });
        l += h;
      } else if (col.children) {
        l += this.record(item as Struct, col.children, c, l, itemAt);
      } else {
        this.add(`${col.path}@${itemAt}`, l, c, 1, w, { kind: "value", value: item, float: col.float });
        l += 1;
      }
    });
    if (long) {
      this.add(`${key}:more`, l, c, 1, w, { kind: "more", list: key, label: col.label, more: list.length - items.length, open });
      l += 1;
    }
    return l - line;
  }
}

function headerCells(cols: Col[], c0: number, row: number, rows: number, out: Cell[]) {
  let c = c0;
  for (const col of cols) {
    const children = col.kind === "record" || col.kind === "list" ? col.children : null;
    const fold = col.kind === "folded" ? "folded" : col.kind === "record" || col.kind === "list" ? "open" : null;
    const content: Content = { kind: "head", label: col.label, path: col.path, fold };
    if (children) {
      out.push({ key: `${col.path}:head`, row, col: c, rowSpan: 1, colSpan: width(col), content, stickyRow: row });
      let inner = c;
      if (col.kind === "list") {
        for (let k = 0; k < col.levels - 1; k++) {
          const content: Content = { kind: "blank" };
          out.push({ key: `${col.path}:head${k}`, row: row + 1, col: inner++, rowSpan: rows - row - 1, colSpan: 1, content, stickyRow: row + 1 });
        }
      }
      headerCells(children, inner, row + 1, rows, out);
    } else {
      out.push({ key: `${col.path}:head`, row, col: c, rowSpan: rows - row, colSpan: width(col), content, stickyRow: row });
    }
    c += width(col);
  }
}

/** Marks the columns of `cols`, from column `c`, that are pinned themselves or under a pinned column. */
function markPinned(cols: Col[], c: number, above: boolean, view: ResultView, out: boolean[]) {
  for (const col of cols) {
    const pinned = above || view.pinned.has(col.path);
    const children = col.kind === "record" || col.kind === "list" ? col.children : null;
    if (children) {
      const inner = c + (col.kind === "list" ? col.levels - 1 : 0);
      if (pinned) out.fill(true, c, inner);
      markPinned(children, inner, pinned, view, out);
    } else if (pinned) {
      out.fill(true, c, c + width(col));
    }
    c += width(col);
  }
}

/**
 * Splits each cell that spans pinned and unpinned columns where the two meet,
 * so that every piece either sticks or scrolls. The first piece keeps the
 * cell's key and content. The others are blank, except that a header's later
 * pinned pieces repeat it (see `Cell.whenStuck`).
 */
function splitAtPinEdges(cells: Cell[], pinned: boolean[]): Cell[] {
  const out: Cell[] = [];
  for (const cell of cells) {
    const end = cell.col + cell.colSpan;
    let start = cell.col;
    for (let c = start + 1; c <= end; c++) {
      if (c < end && pinned[c] === pinned[start]) continue;
      const first = start === cell.col;
      const repeat = !first && pinned[start] && cell.content.kind === "head";
      const piece: Cell = {
        ...cell,
        key: first ? cell.key : `${cell.key}:${start}`,
        col: start,
        colSpan: c - start,
        content: first || repeat ? cell.content : { kind: "blank" },
      };
      if (c < end) piece.joined = true;
      if (repeat) piece.whenStuck = true;
      out.push(piece);
      start = c;
    }
  }
  return out;
}

/** The grid for `list`, whose column is `col` (a list column, as `columnOf` gives it). */
export function layoutGrid(list: unknown[], col: Extract<Col, { kind: "list" }>, view: ResultView): GridLayout {
  const children = col.children;
  const headerRows = children ? headerDepth(children) : 0;
  const cells: Cell[] = [];
  if (children) {
    for (let k = 0; k < col.levels - 1; k++) {
      cells.push({ key: `:head${k}`, row: 0, col: k, rowSpan: headerRows, colSpan: 1, content: { kind: "blank" }, stickyRow: 0 });
    }
    headerCells(children, col.levels - 1, 0, headerRows, cells);
  }
  const layout = new Layout(headerRows, view);
  layout.list(list, col, 0, 0, "", false);
  cells.push(...layout.cells);
  const columns = width(col);
  const pinned: boolean[] = new Array(columns).fill(false);
  if (children) markPinned(children, col.levels - 1, false, view, pinned);
  return { columns, headerRows, pinned, cells: splitAtPinEdges(cells, pinned) };
}
