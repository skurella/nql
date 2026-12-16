import { loadWasmBridge } from "/home/user/nql/web/tests/support/wasmBridge.mjs";
import { loadPyodideBridge } from "/home/user/nql/web/tests/support/pyodideBridge.mjs";
const wasm = await loadWasmBridge(); const py = await loadPyodideBridge();
for (const q of ['float("nan")', 'float("inf")', '-float("inf")', '1e308 * 10.0', '[float("nan"), 1.0]', '{a: float("nan")}', 'float("nan") = float("nan")', 'float("-0.0")', '1e999', 'group([float("nan"), float("nan")], by: {k: it})', 'sum([float("inf"), -float("inf")])', 'text(float("nan"))', 'sort([2.0, float("nan"), 1.0])', '1.0 % 0.0', 'float("infinity")', 'float(" 1 ")', 'float("1_0")', 'float("NaN")', 'float("١")']) {
  const show = (r) => r.ok ? r.result : `${r.error.kind}: ${r.error.message}`;
  console.log(q, "=>", show(wasm.run("sample", q)), "| py:", show(py.run("sample", q)));
}
