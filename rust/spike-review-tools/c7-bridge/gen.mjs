import { nodeLoader } from "/home/user/nql/web/scripts/nqlNode.mjs";
import { WasmCompiler } from "/home/user/nql/web/lib/nqlWasmRuntime.ts";
import { sampleCatalogJson } from "/home/user/nql/web/lib/.generated/nqlWasm.ts";
import { loadWasmBridge } from "/home/user/nql/web/tests/support/wasmBridge.mjs";
import { corpusEntries } from "/home/user/nql/web/tests/support/corpus.mjs";
console.error = () => {};
const a = await WasmCompiler.create(nodeLoader, sampleCatalogJson);
const b = await WasmCompiler.create(nodeLoader, sampleCatalogJson);
console.log("gen0 glue shared:", a.currentGlue === b.currentGlue);
const trap = (c) => { const real = c.session; c.session = { run: () => c.currentGlue.panic_for_test(), check: real.check.bind(real), schema: () => real.schema() }; try { c.runQuery("1"); } catch (e) { return String(e); } };
console.log(trap(a)); await a.ready();
console.log(trap(b)); await b.ready();
console.log("after both rebuilt, glue shared:", a.currentGlue === b.currentGlue);
// a trap during rebuild / concurrent ready
console.log(trap(a)); const p1 = a.ready(), p2 = a.ready(); console.log("same recovery promise", p1 === p2); await p1; console.log(a.runQuery("1+1").result, a.isBroken);
// is a trapped instance reused by a new compiler?
const c = await WasmCompiler.create(nodeLoader, sampleCatalogJson);
console.log("new compiler after traps runs on gen0 (trapped) instance:", c.runQuery("1+1").result);
// NaN / inf / bigint in corpus results
const wasm = await loadWasmBridge();
const counts = { nan: 0, inf: 0, big: 0, negzero: 0 };
const walk = (v) => { if (typeof v === "number") { if (Number.isNaN(v)) counts.nan++; else if (!Number.isFinite(v)) counts.inf++; else if (Object.is(v, -0)) counts.negzero++; } else if (typeof v === "bigint") counts.big++; else if (Array.isArray(v)) v.forEach(walk); else if (v && typeof v === "object") Object.values(v).forEach(walk); };
for (const [name, qs] of corpusEntries) for (const q of qs) { const r = wasm.run(name, q); if (r.ok) walk(r.result); }
console.log(counts);
const { resultJson } = await import("/home/user/nql/web/lib/resultJson.ts");
console.log(resultJson([NaN, Infinity, -Infinity, null, -0, 5n, 5]));
