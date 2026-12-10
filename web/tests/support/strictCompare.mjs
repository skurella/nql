/**
 * A strict comparison of what the two bridges hand over, before any rendering:
 * `resultJson` writes NaN and infinities as `null`, a bigint and a number alike,
 * and drops key order, so the snapshot text cannot see those.
 */

/**
 * The first difference between `expected` and `actual` as `path: what`, or
 * null if there is none. Same type (`typeof`, array or object, null), same
 * value by `Object.is` (so `-0` is not `0`, NaN is NaN, a bigint is not a
 * number), same keys in the same order.
 */
export function strictDifference(expected, actual, path = "$") {
  const kind = (value) => (value === null ? "null" : Array.isArray(value) ? "array" : typeof value);
  if (kind(expected) !== kind(actual)) return `${path}: ${kind(expected)} ${show(expected)} vs ${kind(actual)} ${show(actual)}`;
  switch (kind(expected)) {
    case "array": {
      if (expected.length !== actual.length) return `${path}: length ${expected.length} vs ${actual.length}`;
      for (let index = 0; index < expected.length; index++) {
        const difference = strictDifference(expected[index], actual[index], `${path}[${index}]`);
        if (difference !== null) return difference;
      }
      return null;
    }
    case "object": {
      for (const value of [expected, actual]) {
        const prototype = Object.getPrototypeOf(value);
        if (prototype !== Object.prototype && prototype !== null) return `${path}: not a plain object`;
      }
      const expectedKeys = Object.keys(expected);
      const actualKeys = Object.keys(actual);
      if (expectedKeys.length !== actualKeys.length || expectedKeys.some((key, index) => key !== actualKeys[index])) {
        return `${path}: keys ${JSON.stringify(expectedKeys)} vs ${JSON.stringify(actualKeys)}`;
      }
      for (const key of expectedKeys) {
        const difference = strictDifference(expected[key], actual[key], `${path}.${key}`);
        if (difference !== null) return difference;
      }
      return null;
    }
    default:
      return Object.is(expected, actual) ? null : `${path}: ${show(expected)} vs ${show(actual)}`;
  }
}

function show(value) {
  return typeof value === "bigint" ? `${value}n` : Object.is(value, -0) ? "-0" : typeof value === "string" ? JSON.stringify(value) : String(value);
}

/**
 * What Pyodide hands over for a run, as the Rust compiler's contract (rust/SPIKE.md)
 * has it: a Python None is `undefined`, which is `null` for `error.span`,
 * `error.snippet`, `check.error` and `check.spans`, and the text plan's
 * literals are NQL's. Every other `undefined` stays, and fails the comparison.
 */
export function pyodideRun(run, rewritePlan) {
  if (run.ok) return { ...run, plan: rewritePlan(run.plan) };
  return { ...run, error: nullableError(run.error) };
}

export function pyodideCheck(check) {
  return { error: check.error == null ? null : nullableError(check.error), spans: check.spans ?? null };
}

function nullableError(error) {
  return { ...error, span: error.span ?? null, snippet: error.snippet ?? null };
}
