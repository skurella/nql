/**
 * node:test keeps a snapshot file's entries that no test produces: a test that
 * is renamed or removed leaves its old entry behind until the next full update.
 * Declare a test file's snapshot tests through `snapshotEntries`, which records
 * each test's entry, and end the file with `testNoStaleEntries()`, which fails
 * if the snapshot file holds any other entry.
 */

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";

/** The entries of a test file's snapshot file, by name (`<full test name> 1`). */
export function committedSnapshot(testFileUrl) {
  // The file is a script that assigns each entry to `exports`, as node:test reads it.
  const stored = {};
  new Function("exports", readFileSync(`${fileURLToPath(testFileUrl)}.snapshot`, "utf8"))(stored);
  return stored;
}

/** `testFileUrl` is the test file's `import.meta.url`; each test takes one snapshot. */
export function snapshotEntries(testFileUrl) {
  const snapshotPath = `${fileURLToPath(testFileUrl)}.snapshot`;
  const declared = new Set();
  const suites = [];
  return {
    /** `describe`, for suites holding snapshot tests. Its body runs at once, as node:test runs it. */
    describe(name, fn) {
      describe(name, () => {
        suites.push(name);
        try {
          fn();
        } finally {
          suites.pop();
        }
      });
    },
    /** `test`, for a test that takes one snapshot: node:test names its entry `<full name> 1`. */
    test(name, fn) {
      declared.add(`${[...suites, name].join(" > ")} 1`);
      test(name, fn);
    },
    /** A test that fails if the snapshot file holds an entry none of the declared tests produces. */
    testNoStaleEntries() {
      // Updating rewrites the file with only the tests that ran.
      const updating = process.execArgv.includes("--test-update-snapshots");
      test("no stale snapshot entries", { skip: updating && "updating snapshots" }, () => {
        if (!existsSync(snapshotPath)) return;
        const stored = committedSnapshot(testFileUrl);
        const stale = Object.keys(stored).filter((key) => !declared.has(key));
        assert.deepEqual(stale, [], `${snapshotPath} holds entries no test produces; rerun \`npm run test:update-snapshots\``);
      });
    },
  };
}
