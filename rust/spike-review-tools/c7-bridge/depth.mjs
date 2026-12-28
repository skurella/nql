import { sampleCatalogJson } from "/home/user/nql/.claude/worktrees/agent-a43016dc46a27a995/web/lib/.generated/nqlWasm.ts";
import { loadCompiler } from "/home/user/nql/.claude/worktrees/agent-a43016dc46a27a995/web/scripts/nqlNode.mjs";
const c = await loadCompiler(sampleCatalogJson);
const makes = {
  struct: (n) => `${"{a: ".repeat(n)}1${"}".repeat(n)}`,
  binary: (n) => `1${" + 1".repeat(n)}`,
  list: (n) => `${"[".repeat(n)}1${"]".repeat(n)}`,
  call: (n) => `${"flatten(".repeat(n)}customers${")".repeat(n)}`,
};
for (const [name, make] of Object.entries(makes)) {
  let n = 1;
  while (c.runQuery(make(n + 1)).ok || c.runQuery(make(n + 1)).error.kind !== "parse") n++;
  const r = c.runQuery(make(n));
  console.log(name, n, r.ok, r.ok ? "" : r.error.message.slice(0, 60), c.runQuery(make(n + 1)).error.message);
}
