import type { ReactNode } from "react";

/*
 * Renders a query result as nested tables. NQL data nests, so the view is
 * recursive: a list of structs is a table whose cells may hold further
 * tables; a struct is a field/value table; a list of lists (a value with
 * several list axes, e.g. `customers.orders.{status}`) is one table whose
 * row numbers carry one part per axis (`1.2`).
 *
 * The result arrives as JSON, so an empty list carries no columns.
 */

type Struct = { [key: string]: unknown };

function isStruct(value: unknown): value is Struct {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** The keys of every struct, in first-seen order. */
function unionKeys(structs: Struct[]): string[] {
  const seen = new Set<string>();
  for (const struct of structs) {
    for (const key of Object.keys(struct)) seen.add(key);
  }
  return [...seen];
}

type Row =
  | { path: number[]; kind: "value"; value: unknown }
  | { path: number[]; kind: "empty" };

/**
 * Flattens `depth` list axes into numbered rows. An empty list at any axis
 * becomes one "empty" row so the group stays visible.
 */
function flattenAxes(list: unknown[], depth: number, path: number[] = []): Row[] {
  if (list.length === 0) return [{ path, kind: "empty" }];
  return list.flatMap((item, i) =>
    depth === 1
      ? [{ path: [...path, i + 1], kind: "value" as const, value: item }]
      : flattenAxes(item as unknown[], depth - 1, [...path, i + 1]),
  );
}

interface Axes {
  /** The number of list axes; null when no branch reaches a leaf. */
  depth: number | null;
  /** The least depth consistent with the branches that end in an empty list. */
  minDepth: number;
  leaves: unknown[];
}

/**
 * The list axes shared by every branch of `list`, and its leaves; null when
 * branches that reach leaves disagree on depth. An empty list ends a branch
 * early, so it only bounds the depth from below.
 */
function listAxes(list: unknown[]): Axes | null {
  if (list.length === 0) return { depth: null, minDepth: 1, leaves: [] };
  if (!list.every(Array.isArray)) return { depth: 1, minDepth: 1, leaves: list };
  let depth: number | null = null;
  let minDepth = 1;
  const leaves: unknown[] = [];
  for (const item of list as unknown[][]) {
    const inner = listAxes(item);
    if (!inner) return null;
    if (inner.depth !== null) {
      if (depth !== null && depth !== inner.depth) return null;
      depth = inner.depth;
    }
    minDepth = Math.max(minDepth, inner.minDepth);
    leaves.push(...inner.leaves);
  }
  if (depth !== null && depth < minDepth) return null;
  return { depth: depth === null ? null : depth + 1, minDepth: minDepth + 1, leaves };
}

function Scalar({ value, quoteStrings }: { value: unknown; quoteStrings: boolean }) {
  if (value === null || value === undefined) return <span className="rtNull">null</span>;
  if (typeof value === "string") {
    if (value === "") return <span className="rtMuted">&quot;&quot;</span>;
    return <span className="rtText">{quoteStrings ? JSON.stringify(value) : value}</span>;
  }
  if (typeof value === "number") return <span className="rtNum">{String(value)}</span>;
  if (typeof value === "boolean") return <span className="rtBool">{String(value)}</span>;
  return <span className="rtText">{String(value)}</span>;
}

function Empty() {
  return <span className="rtMuted">empty</span>;
}

/** The outer group a row belongs to: its path without the last axis. An
 * "empty" row stands for a whole group, so its path is the group. */
function groupKey(row: Row): string {
  return (row.kind === "empty" ? row.path : row.path.slice(0, -1)).join(".");
}

/** Table over rows of structs (`columns` non-null) or of single values. */
function RowsTable({
  rows,
  columns,
  numbered,
}: {
  rows: Row[];
  columns: string[] | null;
  numbered: boolean;
}) {
  const span = columns ? columns.length : 1;
  return (
    <table className="rtTable">
      {columns ? (
        <thead>
          <tr>
            {numbered ? <th className="rtRowNum" /> : null}
            {columns.map((column) => (
              <th key={column}>{column}</th>
            ))}
          </tr>
        </thead>
      ) : null}
      <tbody>
        {rows.map((row, i) => {
          const group = groupKey(row);
          const groupStart = i > 0 && group !== "" && group !== groupKey(rows[i - 1]);
          let cells: ReactNode;
          if (row.kind === "empty") {
            cells = (
              <td colSpan={span}>
                <Empty />
              </td>
            );
          } else if (columns) {
            const struct = row.value as Struct;
            cells = columns.map((column) => (
              <td key={column}>
                {Object.hasOwn(struct, column) ? (
                  <ValueView value={struct[column]} top={false} />
                ) : (
                  <span className="rtMuted">&ndash;</span>
                )}
              </td>
            ));
          } else {
            cells = (
              <td>
                <ValueView value={row.value} top={false} />
              </td>
            );
          }
          return (
            <tr key={row.path.join(".")} className={groupStart ? "rtGroupStart" : undefined}>
              {numbered ? <th className="rtRowNum">{row.path.join(".")}</th> : null}
              {cells}
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function StructTable({ struct }: { struct: Struct }) {
  const keys = Object.keys(struct);
  if (keys.length === 0) return <span className="rtMuted">{"{}"}</span>;
  return (
    <table className="rtTable rtRecord">
      <tbody>
        {keys.map((key) => (
          <tr key={key}>
            <th>{key}</th>
            <td>
              <ValueView value={struct[key]} top={false} />
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function ListView({ list, top }: { list: unknown[]; top: boolean }) {
  if (list.length === 0) return <Empty />;
  const axes = listAxes(list);
  if (axes) {
    const depth = axes.depth ?? axes.minDepth;
    const rows = flattenAxes(list, depth);
    const numbered = top || depth > 1;
    if (axes.leaves.every(isStruct)) {
      const columns = unionKeys(axes.leaves as Struct[]);
      if (columns.length > 0) return <RowsTable rows={rows} columns={columns} numbered={numbered} />;
      // No columns: rows of `{}` (a group with no remaining fields) or only
      // empty groups. Numbered, so the count shows.
      return <RowsTable rows={rows} columns={null} numbered />;
    }
    if (!axes.leaves.some((leaf) => isStruct(leaf) || Array.isArray(leaf))) {
      return <RowsTable rows={rows} columns={null} numbered={numbered} />;
    }
  }
  // Irregular nesting: one numbered row per element, each rendered on its own.
  return <RowsTable rows={flattenAxes(list, 1)} columns={null} numbered />;
}

function ValueView({ value, top }: { value: unknown; top: boolean }) {
  if (Array.isArray(value)) return <ListView list={value} top={top} />;
  if (isStruct(value)) return <StructTable struct={value} />;
  return <Scalar value={value} quoteStrings={top} />;
}

export default function ResultTable({ value }: { value: unknown }) {
  return (
    <div className="rtRoot">
      <ValueView value={value} top />
    </div>
  );
}
