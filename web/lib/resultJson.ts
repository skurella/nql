/**
 * A query result as JSON text. NQL ints are arbitrary-precision; Pyodide hands
 * one with |n| >= 2^53 over as a `bigint`, which
 * `JSON.stringify` rejects. Here it is written as its exact digits, a plain
 * JSON number. A null is written as `null`, and so is `undefined`, which is
 * how Pyodide hands over a Python None outside `runQueryIn`.
 *
 * No runtime `@/` imports: `tests/result-json.test.mjs` imports this directly.
 */
export function resultJson(value: unknown, indent = 0): string {
  return write(value, indent, "", (n) => n.toString());
}

/**
 * A query result as JavaScript source, as `resultJson` writes it except that a
 * `bigint` is written as a bigint literal (`9007199254740993n`), so the value
 * reads back exact. Used to record the tour's results.
 */
export function resultLiteral(value: unknown, indent = 0): string {
  return write(value, indent, "", (n) => `${n}n`);
}

function write(value: unknown, indent: number, pad: string, bigint: (n: bigint) => string): string {
  if (value === null || value === undefined) return "null";
  if (typeof value === "bigint") return bigint(value);
  if (typeof value !== "object") return JSON.stringify(value);
  const inner = pad + " ".repeat(indent);
  const open = indent > 0 ? "\n" + inner : "";
  const separator = indent > 0 ? ",\n" + inner : ",";
  const close = indent > 0 ? "\n" + pad : "";
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    return "[" + open + value.map((item) => write(item, indent, inner, bigint)).join(separator) + close + "]";
  }
  const entries = Object.entries(value);
  if (entries.length === 0) return "{}";
  const colon = indent > 0 ? ": " : ":";
  const fields = entries.map(([key, item]) => JSON.stringify(key) + colon + write(item, indent, inner, bigint));
  return "{" + open + fields.join(separator) + close + "}";
}
