import { expect, test as base, type Locator } from "@playwright/test";

import { playgroundHref } from "../lib/playgroundLink";

// Asserts on behaviour and stable hooks (test ids, CodeMirror's `.cm-content`,
// API requests, data values), not on layout or copy.

// Every test fails on uncaught page errors or failed requests for the site's
// own pages, assets and API.
const test = base.extend<{ siteHealth: void }>({
  siteHealth: [async ({ page, baseURL }, use) => {
    const origin = new URL(baseURL!).origin;
    const problems = { pageErrors: [] as string[], failedAssets: [] as string[] };
    // Third-party requests (web fonts) are not the site's own and would make
    // the test depend on outside network.
    await page.context().route((url) => url.origin !== origin, (route) => route.abort());
    page.on("pageerror", (error) => problems.pageErrors.push(error.message));
    page.on("requestfailed", (request) => {
      const failure = request.failure()?.errorText ?? "";
      // Next.js cancels prefetches on navigation.
      if (isOwnRequest(request.url(), origin) && !failure.includes("ERR_ABORTED")) {
        problems.failedAssets.push(`${request.url()}: ${failure}`);
      }
    });
    page.on("response", (response) => {
      if (isOwnRequest(response.url(), origin) && response.status() >= 400) {
        problems.failedAssets.push(`${response.url()}: HTTP ${response.status()}`);
      }
    });
    await use();
    expect(problems.pageErrors, "uncaught page errors").toEqual([]);
    expect(problems.failedAssets, "failed requests to the site").toEqual([]);
  }, { auto: true }],
});

function isOwnRequest(url: string, origin: string): boolean {
  const { origin: requestOrigin, pathname } = new URL(url);
  return requestOrigin === origin && pathname !== "/favicon.ico";
}

test("landing and language pages render", async ({ page }) => {
  for (const path of ["/", "/language"]) {
    const response = await page.goto(path);
    expect(response?.ok(), path).toBe(true);
    await expect(page.locator("main")).toBeVisible();
    await page.waitForLoadState("networkidle");
  }
});

// A page built ahead of time would show the commit variable's build-time value.
test("every page's footer shows the commit the site runs", async ({ page, request }) => {
  const { git_sha: commit } = await (await request.get("/api/health")).json();
  expect(commit).not.toBe("dev");
  for (const path of ["/", "/language", "/playground"]) {
    await page.goto(path);
    await expect(page.getByTestId("commit"), path).toHaveText(commit);
    await page.waitForLoadState("networkidle");
  }
});

test("playground runs queries", async ({ page }) => {
  test.setTimeout(120_000);
  await page.goto(playgroundHref('customers.{name: "Zoë"}'));
  // The query editor is the page's first CodeMirror instance.
  const editor = page.locator(".cm-content").first();

  await test.step("a shared link opens the playground with its query", async () => {
    // The editor chunk mounts while the compiler loads.
    await expect(editor).toHaveText('customers.{name: "Zoë"}', { timeout: 30_000 });
    await expect(page).toHaveURL(/\/playground$/);
    // Feedback is about a run, so it waits for one.
    await expect(page.locator("#feedback")).toBeDisabled();
  });

  await test.step("valid query via Ctrl/Cmd+Enter shows its result", async () => {
    // `carol@example.com` is a data value, not query text, so it shows only
    // once the query has run, however the result is rendered.
    await replaceText(editor, "customers.{email}");
    const run = page.getByTestId("run-button");
    // With a non-empty query, Run is enabled once the compiler is ready.
    await expect(run).toBeEnabled({ timeout: 90_000 });
    await editor.press("ControlOrMeta+Enter");
    await expect(page.getByText("carol@example.com").first()).toBeVisible();
  });

  await test.step("the query plan draws as a graph", async () => {
    await page.getByRole("button", { name: "Query Plan" }).click();
    await expect(page.getByRole("button", { name: "0: scan customers" })).toBeVisible();
    await page.getByRole("button", { name: "Result" }).click();
  });

  await test.step("an int beyond 2^53 runs and shows its exact digits", async () => {
    await replaceText(editor, "{big: 9007199254740993}");
    await page.getByTestId("run-button").click();
    // The query text has the digits too: look only in the output panel.
    const output = page.locator(".pgOutputBody");
    await expect(output.getByText("9007199254740993", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "JSON" }).click();
    await expect(output.getByText('"big": 9007199254740993')).toBeVisible();
    await page.getByRole("button", { name: "Result" }).click();
  });

  await test.step("feedback sends the run with the exact digits and the Turnstile token", async () => {
    // Stands in for Turnstile's script, whose challenge passes at once. The
    // route itself, which checks the token with Cloudflare, is left out:
    // the test does not depend on outside network.
    await page.route("https://challenges.cloudflare.com/turnstile/**", (route) =>
      route.fulfill({
        contentType: "text/javascript",
        body: `window.turnstile = {
          render(container, options) { setTimeout(() => options.callback("XXXX.DUMMY.TOKEN.XXXX"), 0); return "widget"; },
          reset() {},
          remove() {},
        };`,
      }),
    );
    await page.route("**/api/feedback", (route) => route.fulfill({ json: { ok: true } }));
    const feedback = page.locator("#feedback");
    await feedback.click();
    await feedback.pressSequentially("exact");
    const sent = page.waitForRequest((r) => r.url().endsWith("/api/feedback") && r.method() === "POST");
    await page.getByRole("button", { name: "Submit feedback" }).click();
    expect((await sent).postDataJSON()).toEqual({
      query: "{big: 9007199254740993}",
      outcome: { ok: true, result_json: '{"big":9007199254740993}' },
      feedback: "exact",
      turnstile_token: "XXXX.DUMMY.TOKEN.XXXX",
      honeypot: "",
    });
    await expect(page.getByText("Thanks.")).toBeVisible();
    await page.unroute("**/api/feedback");
  });

  await test.step("result columns fold and hide", async () => {
    await replaceText(editor, "customers.{name, orders.{created}}");
    await page.getByTestId("run-button").click();
    await expect(page.getByText("2024-02-20")).toBeVisible();
    // Folding a list column leaves one count per row.
    await page.getByRole("button", { name: "orders", exact: true }).click();
    await expect(page.getByText("2024-02-20")).toHaveCount(0);
    await expect(page.getByText("2 rows")).toBeVisible();
    await page.getByRole("button", { name: "Columns" }).click();
    await page.getByRole("checkbox", { name: "name" }).uncheck();
    await expect(page.getByText("Alice")).toHaveCount(0);
  });

  await test.step("queries at the parser's depth limit run, and one level more is an error", async () => {
    const output = page.locator(".pgOutputBody");
    const run = page.getByTestId("run-button");
    // The deepest query the parser accepts is 256 levels, each recursive construct in its own
    // stack: Rust's (an 8 MB wasm stack) and the browser's.
    const struct = (n: number) => `${"{a: ".repeat(n)}1${"}".repeat(n)}`;
    const binary = (n: number) => `1${" + 1".repeat(n)}`;
    const list = (n: number) => `${"[".repeat(n)}1${"]".repeat(n)}`;

    await replaceText(editor, binary(255));
    await run.click();
    await expect(output.getByText("256", { exact: true })).toBeVisible();

    await replaceText(editor, list(255));
    await run.click();
    await expect(run).toBeEnabled();
    await expect(page.locator(".pgErrorBadge")).toHaveCount(0);

    await replaceText(editor, struct(127));
    await run.click();
    await expect(run).toBeEnabled();
    await expect(page.locator(".pgErrorBadge")).toHaveCount(0);

    // Casts and `?` on a value do not type-check: the builder's error, not a trap.
    const casts = `${"1::(".repeat(255)}int${")".repeat(255)}`;
    for (const illTyped of [`1${" ?".repeat(255)}`, `1${"::int".repeat(255)}`, casts]) {
      await replaceText(editor, illTyped);
      await run.click();
      await expect(page.locator(".pgErrorBadge")).toHaveText("annotation");
    }
    const listType = `${"list(".repeat(255)}int${")".repeat(255)}`;
    await replaceText(editor, listType);
    await run.click();
    await expect(run).toBeEnabled();
    await expect(page.locator(".pgErrorBadge")).toHaveCount(0);

    for (const tooDeep of [binary(256), struct(128)]) {
      await replaceText(editor, tooDeep);
      await run.click();
      await expect(page.locator(".pgErrorBadge")).toHaveText("parse");
      await expect(output.getByText("expression nested too deeply")).toBeVisible();
    }
  });

  await test.step("invalid query via the Run button shows an error", async () => {
    await replaceText(editor, "customers.{");
    await page.getByTestId("run-button").click();
    await expect(page.locator(".pgErrorBadge")).toHaveText("parse");
  });

  await test.step("the check while typing marks an error once the caret leaves it", async () => {
    const marked = editor.locator(".cm-lintRange-error");
    await editor.press("ControlOrMeta+a");
    // Typed key by key, so the editor auto-closes the brace: `customers.{n: }`
    // with the caret before `}`, where the parse error is.
    await page.keyboard.type("customers.{n: ");
    // Past the typing pause after which the check runs.
    await page.waitForTimeout(2_500);
    await expect(marked).toHaveCount(0);
    await page.keyboard.press("End");
    await expect(marked).toHaveCount(1);
  });

  await test.step("edits survive a reload", async () => {
    await replaceText(editor, "customers.{name}");
    await page.reload();
    await expect(editor).toHaveText("customers.{name}", { timeout: 30_000 });
  });

  await test.step("a shared link loads on a fresh page and leaves the URL", async () => {
    // Via another page, so this is a hard load rather than a hashchange.
    await page.goto("/language");
    await page.goto(playgroundHref("1 + 2"));
    await expect(editor).toHaveText("1 + 2", { timeout: 30_000 });
    await expect(page).toHaveURL(/\/playground$/);
    // Clearing the fragment too early on a hard load wipes the router's
    // history state, which breaks Back/Forward within the app.
    expect(await page.evaluate(() => window.history.state)).not.toBeNull();
  });
});

/**
 * Replaces the editor's text through CodeMirror's own select-all. `fill`
 * selects the text in the DOM; any editor update that lands before CodeMirror
 * reads that selection (focusing the editor, an error marking) writes the old
 * caret back, so the text is appended instead.
 */
async function replaceText(editor: Locator, text: string) {
  await editor.press("ControlOrMeta+a");
  await editor.page().keyboard.insertText(text);
}

