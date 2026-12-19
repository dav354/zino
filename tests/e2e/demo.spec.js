const { test, expect } = require("@playwright/test");

async function expectDemoControls(page) {
  await expect(
    page.locator("form, input, button:not([data-tasks] button)"),
  ).toHaveCount(0);
  await expect(page.getByRole("button")).toHaveText([
    "Tasks",
    "History",
    "Collapse",
  ]);
}

test("demo stays synthetic without a login or a session", async ({ page }) => {
  await page.goto("/?source=live");
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  await expectDemoControls(page);
  await expect(page.locator("main tr[data-pool]")).toHaveCount(2);
  const response = await page.request.get("/api/v1/pools?source=live");
  expect(response.status()).toBe(200);
  const body = await response.json();
  expect(body.source).toBe("demo");
  expect(body.observed_at).toBeNull();
  expect(body.pools.map((p) => p.name)).toEqual(["demo-media", "demo-backup"]);
  for (const pool of body.pools) {
    const row = page.locator(`tr[data-pool="${pool.name}"]`);
    await expect(row).toHaveAttribute("data-guid", pool.guid);
    await expect(row.locator('[data-field="health"]')).toHaveText(pool.health);
    await expect(row.locator('[data-field="size_bytes"]')).toHaveAttribute(
      "data-bytes",
      String(pool.size_bytes),
    );
  }
  const inventory = await (
    await page.request.get("/api/v1/inventory?source=live")
  ).json();
  expect(inventory.source).toBe("demo");
  expect(inventory.pools.data).toEqual(body.pools);
  expect((await page.request.get("/login")).status()).toBe(404);
  expect((await page.request.post("/api/v1/pools")).status()).toBe(405);
  await page.reload();
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  expect(await page.context().cookies()).toEqual([]);
});

test("every demo view stays marked while navigating", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("link", { name: "demo-backup" }).first().click();
  await expect(page).toHaveURL(/\/pools\/demo-backup$/);
  await expect(page.locator('tr[data-vdev="sdf"]')).toContainText("FAULTED");
  await page.getByRole("link", { name: "photos" }).click();
  await expect(page).toHaveURL(/\/datasets\/demo-media\/photos$/);
  await expect(
    page.locator('tr[data-property="compression"] [data-field="source"]'),
  ).toHaveText("Inherited from demo-media");
  for (const path of ["/", "/pools/demo-backup", "/datasets/demo-media/vm"]) {
    await page.goto(path);
    await expect(page.getByText("Demo · synthetic data")).toBeVisible();
    await expectDemoControls(page);
  }
});

test("the task panel follows the synthetic scrub on every page", async ({
  page,
}) => {
  await page.clock.install();
  const keepalives = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/keepalive")) keepalives.push(r.url());
  });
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
    await expect(scrub.locator('[data-field="actor"]')).toHaveText("unknown");
    await expect(scrub.locator('[data-field="progress"]')).toHaveText(
      /^63\.9 % \(3\.2 TiB of 5\.0 TiB\)$/,
    );
    await expect(
      panel.locator('tr[data-state="completed"] [data-field="origin"]'),
    ).toHaveText("zfs-scrub@demo-backup.service");
    await expectDemoControls(page);
  }
  await page.getByRole("button", { name: "History" }).click();
  const history = page.locator("#panel-history tbody tr");
  await expect(history).toHaveCount(4);
  await expect(history.first()).toContainText("eid=14");
  await expect(page).toHaveURL(/\/datasets\/demo-media\/vm$/);
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  await page.clock.fastForward("05:01");
  const cells = await history.locator("td").allTextContents();
  await page.getByRole("link", { name: "Full history" }).click();
  await expect(page).toHaveURL(/\/history$/);
  await expect(page.locator("tr[data-source] td")).toHaveText(cells);
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  expect(keepalives).toEqual([]);
});

test("without scripts the panel shows the tasks as of page load", async ({
  browser,
}) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto("/");
  const panel = page.getByRole("region", { name: "Tasks" });
  await expect(panel.locator("[data-stream]")).toHaveText("As of page load.");
  await expect(panel.locator("tbody tr")).toHaveCount(2);
  await expect(panel.getByRole("button")).toHaveCount(0);
  await expect(panel.getByRole("separator")).toHaveCount(0);
  await expect(
    panel.locator('tr[data-state="running"] [data-field="remaining"]'),
  ).toHaveText("2 h 2 min");
  await panel.getByRole("link", { name: "Full history" }).click();
  await expect(page.locator("[data-history] tbody tr")).toHaveCount(4);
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
  await page.getByRole("button", { name: "Collapse" }).press("Enter");
  await expect(handle).toBeHidden();
  await expect(page.locator("[data-stream]")).toBeVisible();
  await page.getByRole("link", { name: "photos" }).click();
  await expect(page).toHaveURL(/\/datasets\/demo-media\/photos$/);
  await page.reload();
  await expect(page.locator("#panel-body")).toBeHidden();
  const expand = page.getByRole("button", { name: "Expand" });
  await expect(expand).toHaveAttribute("aria-expanded", "false");
  await expand.click();
  await expect(panel).toHaveCSS("height", `${chosen}px`);
  expect(
    await page.evaluate(() =>
      JSON.parse(sessionStorage.getItem("zfsui.panel.demo")),
    ),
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
  await expect(page.getByRole("button", { name: "Collapse" })).toBeInViewport();
  await expect(page.getByRole("link", { name: "Dashboard" })).toBeInViewport();
  await page.setViewportSize(viewport);
  await expect(panel).toHaveCSS("height", `${chosen}px`);
  await handle.press("ArrowDown");
  expect((await panel.boundingBox()).height).toBeLessThan(chosen);
});

for (const mode of ["invalid", "blocked"]) {
  test(`panel still works with ${mode} tab storage`, async ({ page }) => {
    await page.addInitScript((mode) => {
      if (mode === "invalid")
        sessionStorage.setItem(
          "zfsui.panel.demo",
          '{"height":-1,"collapsed":true}',
        );
      else
        Object.defineProperty(window, "sessionStorage", {
          get() {
            throw new DOMException("Blocked", "SecurityError");
          },
        });
    }, mode);
    await page.goto("/");
    const handle = page.getByRole("separator");
    const initial = await handle.getAttribute("aria-valuenow");
    await handle.press("ArrowDown");
    await expect(handle).not.toHaveAttribute("aria-valuenow", initial);
    await page.getByRole("button", { name: "History" }).click();
    await expect(page.locator("#panel-history tbody tr")).toHaveCount(4);
    await expect(page.locator("[data-stream]")).toHaveText("Live.");
  });
}

test("inline history is on demand and shares the existing task stream", async ({
  page,
}) => {
  let reads = 0;
  let streams = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/history")) reads++;
    if (r.url().endsWith("/api/v1/events")) streams++;
  });
  await page.goto("/datasets/demo-media/vm");
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  expect(reads).toBe(0);
  const history = page.getByRole("button", { name: "History" });
  await history.press("Enter");
  await expect(history).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#panel-history table")).toBeVisible();
  await page.getByRole("button", { name: "Collapse" }).click();
  await page.getByRole("button", { name: "Expand" }).click();
  await expect(page.locator("#panel-history table")).toBeVisible();
  expect(streams).toBe(1);
  expect(reads).toBe(1);
  await page.goto("/pools/demo-backup");
  await page.reload();
  await expect(page.getByRole("button", { name: "Tasks" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(reads).toBe(1);
});

test("a task update received while collapsed replaces the previous row", async ({
  page,
}) => {
  // The demo sends one snapshot, so inject the pause into its real stream.
  await page.addInitScript(() => {
    window.EventSource = class extends EventSource {
      constructor(url) {
        super(url);
        window.taskStream = this;
      }
    };
  });
  await page.goto("/");
  const scrub = page.locator('[data-state="running"]');
  await expect(scrub).toBeVisible();
  const id = await scrub.getAttribute("data-task");
  await page.getByRole("button", { name: "Collapse" }).click();
  await page.evaluate(async (id) => {
    const { tasks } = await (await fetch("/api/v1/tasks")).json();
    const task = tasks.find((t) => t.id === id);
    task.state = "paused";
    window.taskStream.dispatchEvent(
      new MessageEvent("task", { data: JSON.stringify(task) }),
    );
  }, id);
  await page.getByRole("button", { name: "Expand" }).click();
  const updated = page.locator(`[data-task="${id}"]`);
  await expect(updated).toHaveCount(1);
  await expect(updated.locator('[data-field="state"]')).toHaveText("paused");
});

test("history distinguishes empty, denied, failed and signed-out responses", async ({
  page,
}) => {
  const cases = [
    [{ data: [] }, "No entries"],
    [{ error: "denied" }, "cannot read the system journal"],
    [{ error: "invalid_output" }, "Could not load history"],
    [{ data: [{}] }, "Could not load history"],
    [502, "Could not load history"],
    [401, "sign in again"],
  ];
  await page.goto("/");
  const history = page.getByRole("button", { name: "History" });
  const tasks = page.getByRole("button", { name: "Tasks" });
  const rows = page.locator("#panel-history tbody tr");
  await history.click();
  await expect(rows).toHaveCount(4);
  for (const [result, message] of cases) {
    await page.route(
      "**/api/v1/history",
      (route) =>
        route.fulfill(
          typeof result === "number"
            ? { status: result, body: "raw diagnostic" }
            : { json: { history: result } },
        ),
      { times: 1 },
    );
    await tasks.click();
    await expect(page.locator('[data-state="running"]')).toBeVisible();
    await history.click();
    await expect(page.locator("#panel-history")).toContainText(message);
    await expect(page.locator("#panel-history")).not.toContainText(
      "raw diagnostic",
    );
    await expect(rows).toHaveCount(0);
  }
  await tasks.click();
  await history.click();
  await expect(rows).toHaveCount(4);
});

test("late history cannot replace a newer snapshot or inject markup", async ({
  page,
}) => {
  const payload = "<img src=x onerror=alert(1)>";
  const first = Promise.withResolvers();
  await page.route("**/api/v1/history", (route) => first.resolve(route), {
    times: 1,
  });
  await page.goto("/");
  const history = page.getByRole("button", { name: "History" });
  await history.click();
  const pending = await first.promise;
  await page.getByRole("button", { name: "Tasks" }).click();
  await page.route("**/api/v1/history", (route) =>
    route.fulfill({
      json: {
        history: {
          data: [
            {
              time: "2026-01-01T00:00:00Z",
              source: "zed",
              pool: payload,
              message: payload,
            },
          ],
        },
      },
    }),
  );
  await history.click();
  const row = page.locator("#panel-history tbody tr");
  await expect(row).toContainText(payload);
  await expect(row.locator("img")).toHaveCount(0);
  const finished = page.waitForEvent("requestfinished", (r) =>
    r.url().endsWith("/api/v1/history"),
  );
  await pending.fulfill({ json: { history: { error: "denied" } } });
  await finished;
  await expect(history).toHaveAttribute("aria-pressed", "true");
  await expect(row).toBeVisible();
  await expect(page.locator("#panel-history [role=status]")).toContainText(
    "History snapshot",
  );
});

test("the dashboard shows synthetic host load from one stream", async ({
  page,
}) => {
  const streams = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/metrics")) streams.push(page.url());
  });
  await page.goto("/pools/demo-media");
  await expect(page.locator("[data-metrics]")).toHaveCount(0);
  await page.goto("/");
  const load = page.getByRole("region", { name: "Host load" });
  await expect(load.locator("[data-metrics-status]")).toHaveText(
    "Synthetic sample.",
  );
  await expect(load).toHaveAttribute("data-stale", "false");
  await expect(load.locator('dd[data-metric="ARC"]')).toHaveText(
    "12.0 GiB of 14.0 GiB target (maximum 16.0 GiB)",
  );
  await expect(load.locator('dd[data-metric="CPU busy"]')).toHaveText("23.5 %");
  await expect(load.locator('dd[data-metric="I/O pressure"]')).toHaveText(
    "some 6.2 %, full 5.8 %",
  );
  await expect(load.locator('tr[data-name="demo0"] td')).toHaveText([
    "demo0",
    "48.0 MiB/s",
    "3.0 MiB/s",
  ]);
  await expect(load.locator('tr[data-name="zd0"] td')).toHaveText([
    "zd0 (zvol)",
    "unknown",
    "unknown",
  ]);
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  expect(streams).toEqual([new URL("/", page.url()).href]);
});

test("without scripts the dashboard explains that host load is live only", async ({
  browser,
}) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  let streams = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/metrics")) streams++;
  });
  await page.goto("/");
  await expect(
    page.getByText("Live host load needs JavaScript."),
  ).toBeVisible();
  await expect(page.locator("main tr[data-pool]")).toHaveCount(2);
  expect(streams).toBe(0);
  await context.close();
});

test("failed sources and a lost metrics stream leave tasks alone", async ({
  page,
}) => {
  const sample = {
    observed_at: "2026-12-19T12:00:00Z",
    arc: { error: "denied" },
    cpu: { data: { busy_percent: null } },
    pressure: {
      cpu: { data: { some_avg10_percent: 0 } },
      memory: { error: "unavailable" },
      io: { data: { some_avg10_percent: 1, full_avg10_percent: 0.5 } },
    },
    network: { data: [] },
    disks: { error: "timed_out" },
  };
  let served = 0;
  await page.route("**/api/v1/metrics", (route) => {
    served++;
    if (served > 1) return route.abort();
    return route.fulfill({
      contentType: "text/event-stream",
      body: `event: metrics\ndata: ${JSON.stringify(sample)}\n\n`,
    });
  });
  await page.goto("/");
  const load = page.getByRole("region", { name: "Host load" });
  await expect(load.locator('dd[data-metric="ARC"]')).toHaveText(
    "unavailable (denied)",
  );
  await expect(load.locator('dd[data-metric="CPU busy"]')).toHaveText(
    "unknown",
  );
  await expect(load.locator('dd[data-metric="Memory pressure"]')).toHaveText(
    "unavailable (unavailable)",
  );
  await expect(load.locator("[data-metrics-network] td")).toHaveText("None");
  await expect(load.locator("[data-metrics-disks] td")).toHaveText(
    "unavailable (timed out)",
  );
  await expect(load).toHaveAttribute("data-stale", "true");
  await expect(load.locator("[data-metrics-status]")).toContainText(
    "Values from 2026-12-19T12:00:00Z are stale.",
  );
  await expect(load.locator('dd[data-metric="I/O pressure"]')).toHaveText(
    "some 1.0 %, full 0.5 %",
  );
  await expect(page.locator("[data-tasks] [data-stream]")).toHaveText("Live.");
});
