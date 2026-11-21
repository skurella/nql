import { expect, test as base, type Locator, type Page } from "@playwright/test";

import { playgroundHref } from "../lib/playgroundLink";
import { SMOKE_PASSWORD } from "./env";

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

// /api/auth is left out: its 401 for a wrong password is asserted directly.
function isOwnRequest(url: string, origin: string): boolean {
  const { origin: requestOrigin, pathname } = new URL(url);
  return requestOrigin === origin && pathname !== "/api/auth" && pathname !== "/favicon.ico";
}

// Every page is behind the login gate.
test("landing and language pages render", async ({ page }) => {
  const login = await page.request.post("/api/auth", { data: { password: SMOKE_PASSWORD } });
  expect(login.ok()).toBe(true);
  for (const path of ["/", "/language"]) {
    const response = await page.goto(path);
    expect(response?.ok(), path).toBe(true);
    await expect(page.locator("main")).toBeVisible();
    await page.waitForLoadState("networkidle");
  }
});

test("playground logs in and runs queries", async ({ page }) => {
  test.setTimeout(120_000);
  // Logs in twice (wrong, then right); with the pages test that is three of
  // the five /api/auth attempts the rate limit allows per fresh database.

  // A shared link opened while logged out must survive the login gate.
  await page.goto(playgroundHref('customers.{name: "Zoë"}'));
  const password = page.locator('input[type="password"]');
  // The query editor is the page's first CodeMirror instance.
  const editor = page.locator(".cm-content").first();

  await test.step("wrong password is rejected", async () => {
    await password.fill("not-the-password");
    const auth = page.waitForResponse((r) => r.url().endsWith("/api/auth"));
    await password.press("Enter");
    expect((await auth).status()).toBe(401);
    await expect(password).toBeVisible();
  });

  await test.step("right password opens the playground with the shared query", async () => {
    await password.fill(SMOKE_PASSWORD);
    await password.press("Enter");
    // The editor chunk mounts while Pyodide starts on the main thread.
    await expect(editor).toHaveText('customers.{name: "Zoë"}', { timeout: 30_000 });
    await expect(password).toHaveCount(0);
    await expect(page).toHaveURL(/\/playground$/);
  });

  await test.step("valid query via Ctrl/Cmd+Enter shows its result", async () => {
    // `carol@example.com` is a data value, not query text, so it shows only
    // once the query has run, however the result is rendered.
    await replaceText(editor, "customers.{email}");
    const run = page.getByTestId("run-button");
    // With a non-empty query, Run is enabled once the Pyodide runtime is ready.
    await expect(run).toBeEnabled({ timeout: 90_000 });
    const outcome = loggedOutcome(page);
    await editor.press("ControlOrMeta+Enter");
    expect(await outcome).toMatchObject({ ok: true });
    await expect(page.getByText("carol@example.com").first()).toBeVisible();
  });

  await test.step("the query plan draws as a graph", async () => {
    await page.getByRole("button", { name: "Query Plan" }).click();
    await expect(page.getByRole("button", { name: "0: scan customers" })).toBeVisible();
    await page.getByRole("button", { name: "Result" }).click();
  });

  await test.step("an int beyond 2^53 runs and shows its exact digits", async () => {
    await replaceText(editor, "{big: 9007199254740993}");
    const outcome = loggedOutcome(page);
    await page.getByTestId("run-button").click();
    // The run log carries the exact digits, which /api/run stores as sent.
    expect(await outcome).toMatchObject({ ok: true, result_json: '{"big":9007199254740993}' });
    // The query text has the digits too: look only in the output panel.
    const output = page.locator(".pgOutputBody");
    await expect(output.getByText("9007199254740993", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "JSON" }).click();
    await expect(output.getByText('"big": 9007199254740993')).toBeVisible();
    await page.getByRole("button", { name: "Result" }).click();
  });

  await test.step("result columns fold and hide", async () => {
    await replaceText(editor, "customers.{name, orders.{created}}");
    const outcome = loggedOutcome(page);
    await page.getByTestId("run-button").click();
    expect(await outcome).toMatchObject({ ok: true });
    await expect(page.getByText("2024-02-20")).toBeVisible();
    // Folding a list column leaves one count per row.
    await page.getByRole("button", { name: "orders", exact: true }).click();
    await expect(page.getByText("2024-02-20")).toHaveCount(0);
    await expect(page.getByText("2 rows")).toBeVisible();
    await page.getByRole("button", { name: "Columns" }).click();
    await page.getByRole("checkbox", { name: "name" }).uncheck();
    await expect(page.getByText("Alice")).toHaveCount(0);
  });

  await test.step("invalid query via the Run button shows an error", async () => {
    await replaceText(editor, "customers.{");
    const outcome = loggedOutcome(page);
    await page.getByTestId("run-button").click();
    const logged = await outcome;
    expect(logged).toMatchObject({ ok: false, error: { kind: "parse" } });
    const firstLine = (logged.error.message as string).split("\n")[0];
    await expect(page.getByText(firstLine).first()).toBeVisible();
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

  await test.step("a run whose log fails still shows its outcome", async () => {
    // Aborted, as the site-health check counts any other failure against the test.
    await page.route("**/api/run", (route) => route.abort("aborted"));
    await replaceText(editor, "{answer: 6 * 7}");
    const aborted = page.waitForEvent("requestfailed", (r) => r.url().endsWith("/api/run"));
    await page.getByTestId("run-button").click();
    await aborted;
    await expect(page.locator(".pgOutputBody").getByText("42", { exact: true })).toBeVisible();
    // Feedback needs the run's id, which only the log gives.
    await expect(page.locator("#feedback")).toBeDisabled();
    await page.unroute("**/api/run");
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

/** The outcome the playground logs to /api/run for the next run. */
async function loggedOutcome(page: Page) {
  const request = await page.waitForRequest((r) => r.url().endsWith("/api/run") && r.method() === "POST");
  return request.postDataJSON().outcome;
}
