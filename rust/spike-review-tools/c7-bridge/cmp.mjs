import { loadPyodideBridge } from "/home/user/nql/web/tests/support/pyodideBridge.mjs";
import { loadWasmBridge } from "/home/user/nql/web/tests/support/wasmBridge.mjs";
import { corpusEntries } from "/home/user/nql/web/tests/support/corpus.mjs";
import { siteQueries } from "/home/user/nql/web/tests/siteQueries.mjs";

const py = await loadPyodideBridge();
const wasm = await loadWasmBridge();
const cats = new Map();
function note(cat, example) { if (!cats.has(cat)) cats.set(cat, { n: 0, ex: [] }); const c = cats.get(cat); c.n++; if (c.ex.length < 4) c.ex.push(example); }
function generic(path) { return path.replace(/\[\d+\]/g, "[]").replace(/result(\.[^ ]*|\[\])*/, "result…"); }
function cmp(a, b, path, ctx) {
  if (a === undefined && b === null) { note(`py undefined / rust null @ ${generic(path)}`, ctx); return; }
  const ta = a === null ? "null" : Array.isArray(a) ? "array" : typeof a;
  const tb = b === null ? "null" : Array.isArray(b) ? "array" : typeof b;
  if (ta !== tb) { note(`type ${ta} vs ${tb} @ ${generic(path)}`, `${ctx} :: ${String(a)} vs ${String(b)}`); return; }
  if (ta === "array") { if (a.length !== b.length) { note(`len @ ${generic(path)}`, ctx); return; } a.forEach((x, i) => cmp(x, b[i], `${path}[${i}]`, ctx)); return; }
  if (ta === "object") {
    const ka = Object.keys(a), kb = Object.keys(b);
    if (Object.getPrototypeOf(b) !== Object.prototype) note(`proto @ ${generic(path)}`, ctx);
    if (ka.join("\0") !== kb.join("\0")) { note(`keys [${path.startsWith("run.result")?"…":ka}] vs [${path.startsWith("run.result")?"…":kb}] @ ${generic(path)}`, ctx); }
    for (const k of ka) if (kb.includes(k)) cmp(a[k], b[k], `${path}.${k}`, ctx);
    return;
  }
  if (!Object.is(a, b)) {
    if (path.endsWith(".plan") && wasm.glue.rust_literals_of_python_plan(a) === b) return;
    note(`value @ ${generic(path)}`, `${ctx} :: ${String(a).slice(0,200)} vs ${String(b).slice(0,200)}`);
  }
}
let n = 0;
function one(catalog, query) {
  n++;
  const ctx = `${catalog}: ${JSON.stringify(query).slice(0, 160)}`;
  let w, c;
  try { w = wasm.run(catalog, query); c = wasm.check(catalog, query); } catch (e) { note(`rust threw ${e}`, ctx); return; }
  cmp(py.run(catalog, query), w, "run", ctx);
  cmp(py.check(catalog, query), c, "check", ctx);
}
const which = process.argv[2] ?? "corpus";
if (which === "corpus") {
  for (const [file, qs] of Object.entries(siteQueries)) for (const q of qs) one("sample", q);
  for (const [name, qs] of corpusEntries) for (const q of qs) one(name, q);
  for (const s of ["sample", "university"]) cmp(py.schema(s), wasm.schema(s), "schema", s);
} else {
  const extra = (await import(process.argv[3])).default;
  for (const [catalog, q] of extra) one(catalog, q);
}
console.log("queries", n);
for (const [k, v] of cats) console.log(v.n, k, "\n    ", v.ex.join("\n     "));
