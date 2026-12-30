// The task panel and its history, on the invented NAS.
const { test, expect } = require("@playwright/test");

const treeLink = (page, path) => page.locator(`#tree a[href="${path}"]`);
const toggle = (page) => page.locator("#panel-toggle");
const photosPath = "/datasets/demo-media/photos";

test("the task panel follows a running scrub on every page", async ({
  page,
}) => {
  for (const path of ["/", "/pools/demo-media", "/datasets/demo-media/vm"]) {
    await page.goto(path);
    const panel = page.getByRole("region", { name: "Tasks" });
    await expect(panel.locator("[data-stream]")).toHaveText("Live.");
    const scrub = panel.locator('tr[data-state="running"]');
    await expect(scrub).toHaveCount(1);
    await expect(scrub.locator('[data-field="target"]')).toHaveText(
      "demo-media",
    );
    await expect(scrub.locator('[data-field="origin"]')).toHaveText("External");
    await expect(scrub.locator('[data-field="actor"]')).toHaveCount(0);
    await expect(scrub.locator('[data-field="progress"]')).toHaveText(
      /^6\d\.\d % \(3\.\d TiB of 5\.0 TiB\)$/,
    );
    await expect(
      panel.locator('tr[data-state="completed"] [data-field="origin"]'),
    ).toHaveText("zfs-scrub@demo-backup.service");
  }
  // One list, newest first: the running scrub, what the journal adds and the finished one.
  // The start and the end of a listed scrub are no events of their own.
  const list = page.locator("#task-list tbody tr");
  await expect(list).toHaveCount(6);
  await expect(page.locator("#task-list [data-source]")).toHaveCount(4);
  await expect(list.nth(1)).toContainText("eid=16 class=scrub_resume");
  await expect(list.nth(3)).toHaveAttribute("data-state", "completed");
  await expect(list.nth(5)).toContainText("eid=8 class=scrub_start");
  await expect(page).toHaveURL(/\/datasets\/demo-media\/vm$/);
  const events = page.locator("#task-list [data-source] td");
  const cells = await events.allTextContents();
  await page.getByRole("link", { name: "Full history" }).click();
  await expect(page).toHaveURL(/\/history$/);
  await expect(page.locator("[data-history] [data-source] td")).toHaveText(
    cells,
  );
  // The menu leads there too.
  await page.goto("/shares");
  const entry = page.locator("#host-pages").getByRole("link", {
    name: "History",
  });
  await entry.click();
  await expect(page).toHaveURL(/\/history$/);
  await expect(entry).toHaveAttribute("aria-current", "page");
});

test("a control in the panel opens the dialog and keeps the focus", async ({
  page,
}) => {
  await page.goto("/");
  const stop = page.locator("#task-list").getByRole("button", { name: "Stop" });
  await stop.focus();
  // The list follows the running scrub, and the focus stays on the new button.
  const list = await page.locator("#task-list table").elementHandle();
  await expect
    .poll(() => list.evaluate((e) => e.isConnected), { timeout: 15_000 })
    .toBe(false);
  await expect(stop).toBeFocused();
  await stop.press("Enter");
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("button", { name: "Apply" })).toBeVisible();
  await expect(page).toHaveURL(/\/$/);
  await dialog.getByRole("link", { name: "Cancel" }).click();
});

test("without scripts the panel shows the tasks as of page load", async ({
  browser,
}) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto("/");
  const panel = page.getByRole("region", { name: "Tasks" });
  await expect(panel.locator("[data-stream]")).toHaveText("as of page load");
  await expect(panel.locator("tbody tr")).toHaveCount(2);
  await expect(toggle(page)).toBeHidden();
  await expect(panel.getByRole("separator")).toHaveCount(0);
  await expect(
    panel.locator('tr[data-state="running"] [data-field="remaining"]'),
  ).toHaveText(/^(\d+ h.*|unknown)$/);
  await panel.getByRole("link", { name: "Full history" }).click();
  await expect(page.locator("[data-history] tbody tr")).toHaveCount(6);
  await context.close();
});

test("resize and collapse stay local to the tab across navigation", async ({
  page,
  context,
}) => {
  const other = await context.newPage();
  await other.goto("/");
  await page.goto("/pools/demo-media");
  const panel = page.locator("[data-tasks]");
  const handle = page.getByRole("separator", { name: "Task panel height" });
  const original = (await panel.boundingBox()).height;
  const { x, y } = await handle.boundingBox();
  await page.mouse.move(x + 20, y + 5);
  await page.mouse.down();
  await page.mouse.move(x + 20, y - 35);
  await page.mouse.up();
  await expect(panel).toHaveCSS("height", `${original + 40}px`);
  await handle.focus();
  await handle.press("ArrowUp");
  await expect(handle).toBeFocused();
  const chosen = (await panel.boundingBox()).height;
  expect(chosen).toBeGreaterThan(original + 40);
  await expect(handle).toHaveAttribute("aria-valuenow", String(chosen));
  await toggle(page).press("Enter");
  await expect(handle).toBeHidden();
  await expect(page.locator("[data-stream]")).toBeVisible();
  await treeLink(page, photosPath).click();
  await expect(page).toHaveURL(/\/datasets\/demo-media\/photos$/);
  await page.reload();
  await expect(page.locator("#panel-body")).toBeHidden();
  const expand = toggle(page);
  await expect(expand).toHaveAttribute("aria-expanded", "false");
  await expand.click();
  await expect(panel).toHaveCSS("height", `${chosen}px`);
  expect(
    await page.evaluate(() => JSON.parse(sessionStorage.getItem("zino.panel"))),
  ).toEqual({ height: chosen, collapsed: false });
  await other.reload();
  await expect(other.locator("[data-tasks]")).toHaveCSS(
    "height",
    `${original}px`,
  );
  await other.close();
  const viewport = page.viewportSize();
  await page.setViewportSize({ width: 400, height: 360 });
  await expect
    .poll(async () => (await panel.boundingBox()).height)
    .toBeLessThan(180);
  await expect(handle).toBeInViewport();
  await expect(toggle(page)).toBeInViewport();
  await expect(page.getByText("Storage", { exact: true })).toBeInViewport();
  await page.setViewportSize(viewport);
  await expect(panel).toHaveCSS("height", `${chosen}px`);
  await handle.press("ArrowDown");
  expect((await panel.boundingBox()).height).toBeLessThan(chosen);
});

test("a small window starts with the task panel folded", async ({
  browser,
}) => {
  // As large as a phone, and as a laptop at 200 percent zoom.
  for (const [width, height] of [
    [390, 844],
    [720, 450],
  ]) {
    const context = await browser.newContext({ viewport: { width, height } });
    const page = await context.newPage();
    await page.goto("/");
    await expect(toggle(page)).toHaveAttribute("aria-expanded", "false");
    await expect(page.locator("#panel-body")).toBeHidden();
    const main = await page.locator("#workspace").boundingBox();
    expect(main.height, `${width}`).toBeGreaterThan(height / 2);
    // The choice of the operator counts from then on.
    await toggle(page).click();
    await page.reload();
    await expect(page.locator("#panel-body")).toBeVisible();
    await context.close();
  }
});

for (const mode of ["invalid", "blocked"]) {
  test(`panel still works with ${mode} tab storage`, async ({ page }) => {
    await page.addInitScript((mode) => {
      if (mode === "invalid")
        sessionStorage.setItem("zino.panel", '{"height":-1,"collapsed":true}');
      else
        Object.defineProperty(window, "sessionStorage", {
          get() {
            throw new DOMException("Blocked", "SecurityError");
          },
        });
    }, mode);
    await page.goto("/");
    const handle = page.getByRole("separator", { name: "Task panel height" });
    const initial = await handle.getAttribute("aria-valuenow");
    await handle.press("ArrowDown");
    await expect(handle).not.toHaveAttribute("aria-valuenow", initial);
    await expect(page.locator("#task-list [data-source]")).toHaveCount(4);
    await expect(page.locator("[data-stream]")).toHaveText("Live.");
  });
}

test("earlier events load once, and only into an open panel", async ({
  page,
}) => {
  let reads = 0;
  let streams = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/tasks?events=read")) reads++;
    if (r.url().endsWith("/api/v1/events")) streams++;
  });
  await page.goto("/datasets/demo-media/vm");
  const events = page.locator("#task-list [data-source]");
  await expect(events).toHaveCount(4);
  await toggle(page).click();
  await toggle(page).click();
  await treeLink(page, photosPath).click();
  await expect(page).toHaveURL(/\/photos$/);
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  await expect(events).toHaveCount(4);
  expect(streams).toBe(1);
  expect(reads).toBe(1);
  await toggle(page).click();
  await page.reload();
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  expect(reads).toBe(1);
  await toggle(page).click();
  await expect(events).toHaveCount(4);
  expect(reads).toBe(2);
});

test("a hidden tab reads no journal", async ({ page }) => {
  let reads = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/tasks?events=read")) reads++;
  });
  await page.addInitScript(() => {
    window.away = true;
    Object.defineProperty(document, "hidden", { get: () => window.away });
  });
  await page.goto("/");
  await page.evaluate(() => fetch("/static/tasks.js").then((r) => r.status));
  expect(reads).toBe(0);
  await page.evaluate(() => {
    window.away = false;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect(page.locator("#task-list [data-source]")).toHaveCount(4);
  expect(reads).toBe(1);
});

test("a task update received while collapsed replaces the previous row", async ({
  page,
}) => {
  await page.goto("/");
  const scrub = page.locator('[data-state="running"]');
  await expect(scrub).toBeVisible();
  const id = await scrub.getAttribute("data-task");
  await toggle(page).click();
  // The scrub makes progress all the time, so the next event loads this answer.
  await page.route(/\/tasks(\?|$)/, async (route) => {
    const response = await route.fetch();
    const body = (await response.text()).replaceAll("running", "paused");
    await route.fulfill({ response, body });
  });
  const updated = page.locator(`[data-task="${id}"]`);
  await expect(updated).toHaveAttribute("data-state", "paused");
  await toggle(page).click();
  await expect(updated).toHaveCount(1);
  await expect(updated.locator('[data-field="state"]')).toHaveText("paused");
});

test("a failure stays on the folded bar and pushes no button off the screen", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1366, height: 768 });
  let id = "zino-1";
  await page.route(/\/tasks(\?|$)/, async (route) => {
    const response = await route.fetch();
    const row = `<tr data-task="${id}" data-state="failed"><td data-field="started">2026-12-18T00:00:00Z
      <td data-field="kind">Create filesystem demo-media/${"long-name/".repeat(9)}
      <td>demo-media<td>Zino (alice)
      <td><span data-field="state" class="bad">failed</span> ${"A reason in words. ".repeat(9)}<td></tr>`;
    const body = (await response.text()).replace("</tbody>", `${row}</tbody>`);
    await route.fulfill({ response, body });
  });
  await page.goto("/");
  const failed = page.locator("#panel-failed");
  const row = () => page.locator(`[data-task="${id}"]`);
  await expect(row()).toBeVisible();
  const excess = (body) => body.scrollWidth - body.clientWidth;
  expect(await page.locator("#panel-body").evaluate(excess)).toBe(0);
  await expect(
    page.locator("[data-tasks]").getByRole("button", { name: "Stop scrub" }),
  ).toBeInViewport({ ratio: 1 });
  // It was on the screen, so the folded bar does not repeat it.
  await toggle(page).click();
  await expect(failed).toBeEmpty();
  id = "zino-2";
  await expect(failed).toHaveText("1 failed");
  await expect(failed).toHaveClass("bad");
  await toggle(page).click();
  await toggle(page).click();
  await expect(failed).toBeEmpty();
  await page.reload();
  await expect(row()).toHaveCount(1);
  await expect(failed).toBeEmpty();
});

test("a failed or signed-out reading of events leaves the tasks alone", async ({
  page,
}) => {
  for (const [status, message] of [
    [502, "Could not load earlier events"],
    [401, "sign in again"],
  ]) {
    await page.route(
      "**/tasks?events=read",
      (route) => route.fulfill({ status, body: "raw diagnostic" }),
      { times: 1 },
    );
    await page.goto("/");
    await expect(page.locator('[data-state="running"]')).toBeVisible();
    const note = page.locator("#panel-journal");
    await expect(note).toContainText(message);
    await expect(note).not.toContainText("raw diagnostic");
    await expect(page.locator("#task-list [data-source]")).toHaveCount(0);
  }
});

test("a slow journal delays neither the page nor the tasks", async ({
  page,
}) => {
  const asked = Promise.withResolvers();
  await page.route("**/tasks?events=read", (route) => asked.resolve(route));
  await page.goto("/");
  const pending = await asked.promise;
  const note = page.locator("#panel-journal");
  await expect(note).toHaveText("Loading earlier events…");
  // The scrub goes on meanwhile.
  const scrub = page.locator('#task-list [data-state="running"]').first();
  const before = await scrub.innerText();
  await expect(scrub).not.toHaveText(before, { timeout: 15_000 });
  await expect(note).toHaveText("Loading earlier events…");
  await pending.continue();
  await expect(page.locator("#task-list [data-source]")).toHaveCount(4);
  await expect(note).toContainText("Events of the journal, read");
});

test("the folded bar says on every page what needs attention", async ({
  page,
}) => {
  await page.goto("/");
  const listed = page.locator("#attention + ul > li");
  await expect(listed.filter({ hasText: "SMART findings" })).toHaveCount(1);
  const errors = listed.locator("xpath=self::*[@data-severity='error']");
  await expect(errors).toHaveCount(2);
  const all = await listed.count();
  const text = `2 errors, ${all - 2} warnings`;
  await page.goto("/shares");
  await toggle(page).click();
  await expect(page.locator("#panel-body")).toBeHidden();
  const link = page.locator("#panel-attention a");
  await expect(link).toHaveText(text);
  await expect(link).toHaveClass("error");
  // The link leads to the list and does not unfold the panel.
  await link.click();
  await expect(page).toHaveURL(/\/#attention$/);
  await expect(page.locator("#attention")).toBeInViewport();
  await expect(page.locator("#panel-body")).toBeHidden();
});
