const { readFileSync } = require("node:fs");
const { test, expect } = require("@playwright/test");
const { background, contrast, expectReadable, roles } = require("./contrast");

const treeLink = (page, path) => page.locator(`#tree a[href="${path}"]`);
const toggle = (page) => page.locator("#panel-toggle");
const earlier = (page) =>
  page.getByRole("button", { name: /(Show|Reload) earlier events/ });
const photosPath = "/datasets/demo-media/photos";

test("tree and tabs lead to devices, properties and snapshots", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("link", { name: "demo-backup" }).first().click();
  await expect(page).toHaveURL(/\/pools\/demo-backup$/);
  await expect(page.locator('tr[data-vdev="sdf"]')).toContainText("FAULTED");
  await treeLink(page, photosPath).click();
  await expect(page).toHaveURL(/\/datasets\/demo-media\/photos$/);
  await expect(
    page.locator('tr[data-property="compression"] [data-field="source"]'),
  ).toHaveText("Inherited from demo-media");
  await page.getByRole("link", { name: "Snapshots" }).click();
  const snapshots = page.locator('table[data-section="snapshots"]');
  await expect(snapshots).toContainText("demo-media/photos@daily");
  await expect(snapshots.locator("time").first()).toHaveText(
    "2026-12-18T00:00:00Z",
  );
});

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
    await expect(scrub.locator('[data-field="actor"]')).toHaveText("unknown");
    await expect(scrub.locator('[data-field="progress"]')).toHaveText(
      /^6\d\.\d % \(3\.\d TiB of 5\.0 TiB\)$/,
    );
    await expect(
      panel.locator('tr[data-state="completed"] [data-field="origin"]'),
    ).toHaveText("External");
  }
  await earlier(page).click();
  const history = page.locator("#panel-history tbody tr");
  await expect(history).toHaveCount(4);
  await expect(history.first()).toContainText("eid=14");
  await expect(page).toHaveURL(/\/datasets\/demo-media\/vm$/);
  const cells = await history.locator("td").allTextContents();
  await page.getByRole("link", { name: "Full history" }).click();
  await expect(page).toHaveURL(/\/history$/);
  await expect(page.locator("tr[data-source] td")).toHaveText(cells);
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
  await expect(earlier(page)).toBeHidden();
  await expect(panel.getByRole("separator")).toHaveCount(0);
  await expect(
    panel.locator('tr[data-state="running"] [data-field="remaining"]'),
  ).toHaveText(/^(\d+ h.*|unknown)$/);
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
    await earlier(page).click();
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
  const history = earlier(page);
  await history.press("Enter");
  await expect(page.locator("#panel-history table")).toBeVisible();
  await toggle(page).click();
  await toggle(page).click();
  await expect(page.locator("#panel-history table")).toBeVisible();
  expect(streams).toBe(1);
  expect(reads).toBe(1);
  await page.goto("/pools/demo-backup");
  await page.reload();
  await expect(page.locator("#panel-history table")).toBeHidden();
  expect(reads).toBe(1);
});

test("a task update received while collapsed replaces the previous row", async ({
  page,
}) => {
  // Stop real progress after the snapshot so it cannot overwrite the injected pause.
  await page.addInitScript(() => {
    window.EventSource = class extends EventSource {
      constructor(url) {
        super(url);
        if (url !== "/api/v1/events") return;
        this.addEventListener(
          "snapshot",
          (event) => {
            this.close();
            window.pauseTask = (id) => {
              const task = JSON.parse(event.data).tasks.find(
                (t) => t.id === id,
              );
              task.state = "paused";
              this.dispatchEvent(
                new MessageEvent("task", { data: JSON.stringify(task) }),
              );
            };
          },
          { once: true },
        );
      }
    };
  });
  await page.goto("/");
  const scrub = page.locator('[data-state="running"]');
  await expect(scrub).toBeVisible();
  const id = await scrub.getAttribute("data-task");
  await toggle(page).click();
  await page.waitForFunction(() => window.pauseTask !== undefined);
  await page.evaluate((id) => window.pauseTask(id), id);
  await toggle(page).click();
  const updated = page.locator(`[data-task="${id}"]`);
  await expect(updated).toHaveCount(1);
  await expect(updated.locator('[data-field="state"]')).toHaveText("paused");
});

test("the task panel names a pool whose status is unreadable", async ({
  page,
}) => {
  const snapshot = {
    epoch: "x",
    observed_at: null,
    error: null,
    pool_errors: { archive: "invalid_output" },
    tasks: [],
    operations: [],
  };
  await page.route("**/api/v1/events", (route) =>
    route.fulfill({
      contentType: "text/event-stream",
      // Keep the message on screen instead of reconnecting at once.
      body: `retry: 60000\nevent: snapshot\ndata: ${JSON.stringify(snapshot)}\n\n`,
    }),
  );
  await page.addInitScript(() => {
    window.said = [];
    document.addEventListener("DOMContentLoaded", () => {
      const stream = document.querySelector("[data-stream]");
      new MutationObserver(() => window.said.push(stream.textContent)).observe(
        stream,
        { childList: true },
      );
    });
  });
  await page.goto("/");
  await expect
    .poll(() => page.evaluate(() => window.said))
    .toContain("Unreadable: archive invalid_output.");
  await expect(page.locator("[data-no-tasks]")).toBeHidden();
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
  const history = earlier(page);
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
    await history.click();
    await expect(page.locator('[data-state="running"]')).toBeVisible();
    await expect(page.locator("#panel-history")).toContainText(message);
    await expect(page.locator("#panel-history")).not.toContainText(
      "raw diagnostic",
    );
    await expect(rows).toHaveCount(0);
  }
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
  const history = earlier(page);
  await history.click();
  const pending = await first.promise;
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
  await expect(row).toBeVisible();
  await expect(page.locator("#panel-history [role=status]")).toContainText(
    "Newest first",
  );
});

test("the dashboard shows the host load from one stream", async ({ page }) => {
  const streams = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/metrics")) streams.push(page.url());
  });
  await page.goto("/pools/demo-media");
  await expect(page.locator("[data-metrics]")).toHaveCount(0);
  await page.goto("/");
  const load = page.getByRole("region", { name: "Host load" });
  await expect(load.locator("[data-metrics-status]")).toHaveText(
    /^Line: average\. Shading: peak\. Measured since .+, \d\d:\d\d\.$/,
  );
  await expect(load).toHaveAttribute("data-stale", "false");
  const memory = load.locator('[data-chart="Memory"]');
  await expect(memory).toContainText("14.0 GiB of 32.0 GiB free");
  await expect(memory).toContainText("ARC limit 16.0 GiB");
  await expect(memory).toContainText("ARC hits 97.4 %");
  const now = (series) =>
    load.locator(`tr[data-series="${series}"] td`).first();
  await expect(now("arc")).toHaveText("12.0 GiB");
  await expect(now("other")).toHaveText("6.0 GiB");
  await expect(now("cpu")).toHaveText(/^2[23]\.\d %$/);
  await expect(now("disk_read")).toHaveText(/^4[23]\d\.\d MiB\/s$/);
  await expect(load.locator('[data-chart="Disks"]')).toContainText(
    "Pressure 6.2 %",
  );
  await expect(load.locator(".chart svg")).toHaveCount(4);
  // Devices unfold inside the same chart, with one color each.
  const disks = load.locator('[data-chart="Disks"]');
  const lines = disks.locator("path.average");
  await expect(lines).toHaveCount(2);
  await load.getByRole("button", { name: /^\d+ interfaces?$/ }).press("Enter");
  await expect(load.locator('[data-device="eth0"] td')).toHaveText([
    /^4\d\.\d MiB\/s$/,
    /^[23]\.\d MiB\/s$/,
  ]);
  const unfold = load.getByRole("button", { name: /^\d+ disks$/ });
  await unfold.click();
  await expect(load.locator(".chart svg")).toHaveCount(4);
  const count = await disks.locator('[aria-pressed="true"]').count();
  await expect(lines).toHaveCount(2 * count);
  await expect(
    disks.locator('[data-device="sda"]').getByRole("button"),
  ).toHaveClass("key device-1");
  // A zvol repeats the traffic of the disks, so it starts hidden.
  const zvol = disks.locator('[data-device="zd0"]');
  await expect(zvol.locator("td")).toHaveText(["0 B/s", /B\/s$/, "0.0 %"]);
  const name = zvol.getByRole("button", { name: "zd0 (zvol)" });
  await expect(name).toHaveAttribute("aria-pressed", "false");
  await name.press("Enter");
  await expect(name).toHaveAttribute("aria-pressed", "true");
  await expect(lines).toHaveCount(2 * count + 2);
  await expect(name).toBeFocused();
  // The choice of the charts stays for this tab.
  await page.reload();
  await expect(zvol).toBeVisible();
  await unfold.click();
  await expect(zvol).toHaveCount(0);
  await expect(lines).toHaveCount(2);
  expect(streams).toEqual(Array(2).fill(new URL("/", page.url()).href));
});

test("one range and one crosshair serve every chart", async ({ page }) => {
  const asked = [];
  page.on("request", (r) => {
    const url = new URL(r.url());
    if (url.pathname.includes("/metrics/history/"))
      asked.push(url.pathname.split("/").at(-1));
  });
  await page.goto(photosPath);
  await page.getByRole("link", { name: "Dashboard" }).click();
  const load = page.getByRole("region", { name: "Host load" });
  const heads = load.locator(".strip tr:first-child th:nth-child(2)");
  await expect(heads).toHaveText(["Now", "Now", "Now", "Now"]);
  const plot = load.locator('[data-chart="Memory"] .chart');
  await plot.hover();
  const times = await heads.allTextContents();
  expect(new Set(times).size).toBe(1);
  expect(times[0]).toMatch(/^\d\d:\d\d$/);
  await page.mouse.move(0, 0);
  await expect(heads.first()).toHaveText("Now");
  await load.getByRole("button", { name: "Week" }).press("Enter");
  await expect.poll(() => asked.at(-1)).toBe("week");
  await page.reload();
  await expect(load.getByRole("button", { name: "Week" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(asked[0]).toBe("hour");
  await expect.poll(() => asked.at(-1)).toBe("week");
});

test("new metric intervals refresh history without a polling timer", async ({
  page,
}) => {
  await page.clock.install();
  await page.addInitScript(() => {
    window.EventSource = class extends EventSource {
      constructor(url) {
        super(url);
        if (url !== "/api/v1/metrics") return;
        this.addEventListener(
          "metrics",
          (event) => {
            this.close();
            const sample = JSON.parse(event.data);
            window.nextInterval = () => {
              sample.observed_at = new Date(
                Date.parse(sample.observed_at) + 30000,
              ).toISOString();
              this.dispatchEvent(
                new MessageEvent("metrics", { data: JSON.stringify(sample) }),
              );
            };
          },
          { once: true },
        );
      }
    };
  });
  let requests = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/metrics/history/hour")) requests++;
  });
  await page.goto("/");
  await expect(page.locator('[data-chart="CPU"] svg')).toBeVisible();
  await page.clock.fastForward(12000);
  expect(requests).toBe(1);
  await page.evaluate(() => window.nextInterval());
  await expect.poll(() => requests).toBe(2);
});

test("a range that cannot be loaded leaves the old one named", async ({
  page,
}) => {
  await page.goto("/");
  const status = page.locator("[data-metrics-status]");
  await expect(page.locator('[data-chart="CPU"] svg')).toBeVisible();
  await page.route("**/api/v1/metrics/history/week", (route) => route.abort());
  const range = (name) => page.locator(`[data-range="${name}"]`);
  const shown = (await range("hour").textContent()).trim();
  await range("week").click();
  await expect(status).toHaveText(
    `Could not load the history. Still showing ${shown}.`,
  );
  await range("day").click();
  await expect(status).toHaveText(
    /^Line: average\. Shading: peak\. Measured since .+, \d\d:\d\d\.$/,
  );
});

test("a gap in the history is neither zero nor a line", async ({ page }) => {
  const values = Array(120).fill(50);
  values[0] = 0;
  values.fill(null, 40, 60);
  await page.route("**/api/v1/metrics/history/*", (route) =>
    route.fulfill({
      json: {
        step_seconds: 30,
        end: 1797000000,
        series: { cpu: { average: values, peak: values, mean: 37.5 } },
      },
    }),
  );
  await page.goto("/");
  const line = page.locator('[data-chart="CPU"] path.average');
  await expect(line).toHaveAttribute("d", /^M[^M]+M[^M]+$/);
  await expect(page.locator('tr[data-series="cpu"] td').nth(1)).toHaveText(
    "37.5 %",
  );
  // Moving across a gap must not recreate the curves.
  const kept = await line.evaluate((path) => {
    const plot = path.closest(".chart");
    const { left, width } = plot.getBoundingClientRect();
    plot.dispatchEvent(
      new PointerEvent("pointermove", {
        bubbles: true,
        clientX: left + 68 + (width - 69) * 0.4,
      }),
    );
    return path.isConnected && !!plot.querySelector(".cursor");
  });
  expect(kept).toBe(true);
  // This reading does not say when it began, so the page does not either.
  await expect(page.locator("[data-metrics-status]")).toHaveText(
    "Line: average. Shading: peak.",
  );
  const network = page.locator('tr[data-series="net_send"] td');
  await expect(network.nth(1)).toHaveText("no data");
});

test("the dashboard names what needs attention", async ({ page }) => {
  await page.goto("/");
  const problems = page.locator("[data-problem]");
  await expect(problems).toHaveCount(1);
  await expect(problems).toContainText("demo-backup is DEGRADED");
  await expect(problems).toContainText("sdf is FAULTED");
  const largest = page.locator('table[data-section="largest"] tbody tr');
  await expect(largest).toHaveCount(7);
  await expect(largest.first()).toContainText("1.4 TiB");
  await problems.getByRole("link", { name: "Open pool" }).click();
  await expect(page).toHaveURL(/\/pools\/demo-backup$/);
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
    page.getByText("The load charts need JavaScript."),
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
    memory: { data: { total_bytes: 8 * 2 ** 30, available_bytes: 2 ** 30 } },
    now: {},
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
  const chart = (name) => load.locator(`[data-chart="${name}"]`);
  await expect(chart("Memory")).toContainText("ARC limit unavailable (denied)");
  await expect(chart("Memory")).toContainText(
    "Pressure unavailable (unavailable)",
  );
  await expect(load.locator('tr[data-series="cpu"] td').first()).toHaveText(
    "no data",
  );
  await expect(chart("Disks")).toContainText("unavailable (timed out)");
  await expect(
    load.getByRole("button", { name: /disk|interface/ }),
  ).toHaveCount(0);
  await expect(load).toHaveAttribute("data-stale", "true");
  await expect(load.locator("[data-metrics-status]")).toContainText(
    "Values from 2026-12-19T12:00:00Z are stale.",
  );
  await expect(chart("Disks")).toContainText("Pressure 1.0 %");
  await expect(page.locator("[data-tasks] [data-stream]")).toHaveText("Live.");
});

test("system appearance follows the OS until a fixed choice is made", async ({
  page,
}) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/settings");
  const theme = page.getByRole("combobox", { name: "Theme" });
  await expect(theme).toHaveValue("system");
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await page.emulateMedia({ colorScheme: "light" });
  expect(await background(page)).toBe("rgb(255, 255, 255)");
  await theme.selectOption("dark");
  await page.emulateMedia({ colorScheme: "light" });
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await page.getByRole("link", { name: "demo-backup" }).first().click();
  await expect(page).toHaveURL(/demo-backup$/);
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await page.getByRole("link", { name: "Settings" }).click();
  await expect(theme).toHaveValue("dark");
  await page.getByRole("combobox", { name: "Theme" }).selectOption("system");
  expect(await background(page)).toBe("rgb(255, 255, 255)");
});

test("own appearances meet the contrast targets and palettes keep their colors", async ({
  page,
}) => {
  await page.goto("/settings");
  const theme = page.getByRole("combobox", { name: "Theme" });
  const values = await theme
    .locator("option")
    .evaluateAll((o) => o.map((x) => x.value));
  expect(values).toHaveLength(17);
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    await expectReadable(page, `system ${scheme}`);
  }
  for (const value of values.slice(1)) {
    await theme.selectOption(value);
    await expect(page.locator("html")).toHaveAttribute("data-theme", value);
    // The page background is exactly the palette's surface.
    const r = await roles(page);
    expect(await contrast(page, r.surface, await background(page))).toBe(1);
    if (["light", "dark"].includes(value)) await expectReadable(page, value);
    else
      expect(
        await contrast(page, r.text, r.surface),
        `${value} text`,
      ).toBeGreaterThanOrEqual(4.5);
  }
  // Roles below 4.5:1 stay as their palettes define them (ADR 0021).
  await theme.selectOption("rose-pine-dawn");
  expect((await roles(page)).warning).toBe("#ea9d34");
  await theme.selectOption("one-dark");
  expect((await roles(page)).muted).toBe("#5c6370");
  await treeLink(page, photosPath).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "one-dark");
});

test("tables sort by value and return to the original order", async ({
  page,
}) => {
  await page.goto("/pools/demo-backup");
  const rows = page.locator('table[data-section="topology"] tbody tr');
  const names = () => rows.evaluateAll((r) => r.map((x) => x.dataset.vdev));
  const original = await names();
  const heading = page.getByRole("button", { name: "Device" });
  await heading.focus();
  await heading.press("Enter");
  expect(await names()).toEqual([...original].sort());
  await expect(
    page.getByRole("columnheader", { name: "Device" }),
  ).toHaveAttribute("aria-sort", "ascending");
  await heading.click();
  expect(await names()).toEqual([...original].sort().reverse());
  await heading.click();
  expect(await names()).toEqual(original);
  // 12.0 TiB is more than 8.0 TiB, although "8" sorts after "1".
  await page.goto("/");
  await page.getByRole("button", { name: "Size" }).click();
  const pools = page.locator("main tr[data-pool]");
  await expect(pools.first()).toHaveAttribute("data-pool", "demo-media");
  await page.getByRole("button", { name: "Size" }).click();
  await expect(pools.first()).toHaveAttribute("data-pool", "demo-backup");
});

test("the context menu folds the tree by pointer and keyboard", async ({
  page,
}) => {
  await page.goto(photosPath);
  const homes = treeLink(page, "/datasets/demo-media/homes");
  const child = treeLink(page, "/datasets/demo-media/homes/alex");
  const menu = page.getByRole("menu");
  await homes.click({ button: "right" });
  await expect(menu).toBeInViewport({ ratio: 1 });
  await menu.getByRole("menuitem", { name: "Collapse all below" }).click();
  await expect(child).toBeHidden();
  await expect(menu).toBeHidden();
  await page.reload();
  await expect(child).toBeHidden();
  await homes.focus();
  await homes.press("ArrowRight");
  await expect(child).toBeVisible();
  await homes.click({ button: "right" });
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await page.getByRole("link", { name: "Settings" }).click({ button: "right" });
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(homes).toBeHidden();
});

test("keyboard focus and health labels stay readable at 200 percent zoom", async ({
  page,
}) => {
  // Half the CSS viewport of 1280 × 720 matches 200 percent zoom.
  await page.setViewportSize({ width: 640, height: 360 });
  for (const theme of ["light", "dark"]) {
    {
      await page.goto("/settings");
      await page.getByRole("combobox", { name: "Theme" }).selectOption(theme);
      await page.goto("/pools/demo-backup");
      await page.locator("#user-menu summary").focus();
      await page.keyboard.press("Tab");
      const focused = page.locator(":focus");
      await expect(focused).toHaveAccessibleName("Storage");
      await expect(focused).toBeInViewport();
      const outline = await focused.evaluate((e) => {
        const s = getComputedStyle(e);
        return [s.outlineStyle, s.outlineWidth];
      });
      expect(outline).toEqual(["solid", "2px"]);
      for (let i = 0; i < 3; i++) await page.keyboard.press("Tab");
      await expect(page.locator(":focus")).toBeInViewport();
      const faulted = page.locator('tr[data-vdev="sdf"]');
      await faulted.scrollIntoViewIfNeeded();
      await expect(faulted).toContainText("FAULTED");
      await expectReadable(page, theme);
    }
  }
});

for (const mode of ["invalid", "blocked"]) {
  test(`display defaults survive ${mode} tab storage`, async ({
    page,
    baseURL,
  }) => {
    const external = [];
    page.on("request", (r) => {
      if (!r.url().startsWith(`${baseURL}/`)) external.push(r.url());
    });
    await page.addInitScript((mode) => {
      if (mode === "invalid")
        sessionStorage.setItem("zino.display", '{"theme":"url(x)"}');
      else
        Object.defineProperty(window, "sessionStorage", {
          get() {
            throw new DOMException("Blocked", "SecurityError");
          },
        });
    }, mode);
    await page.goto("/settings");
    await expect(page.locator("html")).not.toHaveAttribute("data-theme");
    await page.getByRole("combobox", { name: "Theme" }).selectOption("nord");
    await expect(page.locator("html")).toHaveAttribute("data-theme", "nord");
    expect(external).toEqual([]);
  });
}

test("without scripts the system appearance applies and no choice is offered", async ({
  browser,
}) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    colorScheme: "dark",
  });
  const page = await context.newPage();
  await page.goto("/");
  await expect(page.getByRole("combobox")).toHaveCount(0);
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await expect(page.locator("main tr[data-pool]")).toHaveCount(2);
  await context.close();
});

// Any refused style or script and any uncaught error fails the test that saw it.
function watch(page) {
  const problems = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  page.on("console", (message) => {
    if (/Content Security Policy/.test(message.text()))
      problems.push(message.text());
  });
  return problems;
}

test("tabs and tree change the URL while tree and tasks keep their state", async ({
  page,
}) => {
  const problems = watch(page);
  let streams = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/events")) streams++;
  });
  await page.goto(photosPath);
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  await toggle(page).click();
  const homes = page.locator('[data-branch="demo-media/homes"] summary');
  await homes.click();
  const alex = treeLink(page, "/datasets/demo-media/homes/alex");
  await expect(alex).toBeHidden();
  await page.getByRole("link", { name: "Snapshots" }).click();
  await expect(page).toHaveURL(`${photosPath}?tab=snapshots`);
  await treeLink(page, "/datasets/demo-media/library").click();
  await expect(page).toHaveURL("/datasets/demo-media/library");
  await expect(page.locator("main h1")).toHaveText("demo-media/library");
  await expect(page).toHaveTitle(/^demo-media\/library /);
  await expect(treeLink(page, "/datasets/demo-media/library")).toBeFocused();
  await expect(alex).toBeHidden();
  await page.goBack();
  await expect(page).toHaveURL(`${photosPath}?tab=snapshots`);
  await expect(page.locator("main h1")).toHaveText("demo-media/photos");
  await expect(page.locator('.tabs [aria-current="page"]')).toContainText(
    "Snapshots",
  );
  await expect(page.locator('#tree [aria-current="page"]')).toHaveAttribute(
    "href",
    photosPath,
  );
  await expect(alex).toBeHidden();
  await expect(page.locator("#panel-body")).toBeHidden();
  expect(streams).toBe(1);
  // A child reached from its parent's page opens the closed branch.
  await page.goto("/datasets/demo-media/homes");
  await page.locator("main").getByRole("link", { name: "alex" }).click();
  await expect(alex).toBeVisible();
  await expect(alex).toHaveAttribute("aria-current", "page");
  expect(problems).toEqual([]);
});

test("a dataset is created in one dialog that returns to its button", async ({
  page,
}, { repeatEachIndex }) => {
  const child = `inbox-${repeatEachIndex}`;
  const problems = watch(page);
  await page.goto("/datasets/demo-media/exchange");
  const opener = page.getByRole("link", { name: "Create dataset" });
  await opener.press("Enter");
  const dialog = page.getByRole("dialog");
  const name = dialog.locator('[name="name"]');
  await expect(name).toBeFocused();
  await name.fill(child);
  await dialog.getByRole("button", { name: "Media" }).click();
  await expect(dialog.locator('[name="recordsize"]')).toHaveValue("1048576");
  await expect(name).toHaveValue(child);
  await name.press("Enter");
  await expect(dialog.locator("[data-command]")).toHaveText(
    `/usr/sbin/zfs create -o atime=off -o recordsize=1048576 -- demo-media/exchange/${child}`,
  );
  await expect(dialog.locator("h1")).toBeFocused();
  await dialog.getByRole("button", { name: "Back to the form" }).click();
  await expect(name).toHaveValue(child);
  await name.fill("bad/name");
  await dialog.getByRole("button", { name: "Preview creation" }).click();
  await expect(dialog.getByRole("alert")).toContainText("valid child name");
  await expect(name).toHaveValue("bad/name");
  await name.fill(child);
  await dialog.getByRole("button", { name: "Preview creation" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    `Done: create filesystem demo-media/exchange/${child}`,
  );
  await expect(dialog).toContainText("read the result back");
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(
    treeLink(page, `/datasets/demo-media/exchange/${child}`),
  ).toBeVisible();
  await expect(opener).toBeFocused();
  await expect(page).toHaveURL("/datasets/demo-media/exchange");
  // Escape leaves without a change and removes the entered values.
  await opener.click();
  await dialog.locator('[name="name"]').fill("dropped");
  await page.keyboard.press("Escape");
  await expect(opener).toBeFocused();
  await expect(page.locator("#dialog-body")).toBeEmpty();
  expect(problems).toEqual([]);
});

test("a dialog explains an ended session and a lost connection", async ({
  page,
}) => {
  await page.goto("/datasets/demo-media/exchange");
  const dialog = page.getByRole("dialog");
  const review = async () => {
    await page.getByRole("link", { name: "Create dataset" }).click();
    await dialog.locator('[name="name"]').fill("never");
    await dialog.getByRole("button", { name: "Preview creation" }).click();
    await expect(dialog.getByRole("button", { name: "Apply" })).toBeVisible();
  };
  const apply = () => dialog.getByRole("button", { name: "Apply" }).click();
  await page.route("**/changes/apply", (route) => route.abort(), { times: 1 });
  await review();
  await apply();
  await expect(dialog.getByRole("alert")).toContainText(
    "The outcome is unknown.",
  );
  await page.keyboard.press("Escape");
  await review();
  await page.context().clearCookies();
  await apply();
  await expect(dialog.locator("h1")).toHaveText("Sign in again");
  await expect(dialog).toHaveCount(1);
});

test("properties change together in one dialog with a live command", async ({
  page,
}) => {
  const problems = watch(page);
  const dialog = page.getByRole("dialog");
  const media = "demo-media/exchange";
  await page.goto(`/datasets/${media}`);
  // The whole row opens the form.
  await page
    .locator('tr[data-property="atime"] td')
    .nth(2)
    .click({ force: true });
  const live = dialog.locator("[data-live-command]");
  await dialog.locator('[name="value"]').selectOption("off");
  await expect(dialog.locator('[name="action"][value="set"]')).toBeChecked();
  await expect(live).toHaveText(`/usr/sbin/zfs set -- atime=off ${media}`);
  await dialog.getByText("Change more properties").click();
  await dialog.locator('[name="quota"]').fill("500G");
  await expect(live).toHaveText(
    `/usr/sbin/zfs set -- atime=off ${media}\n/usr/sbin/zfs set -- quota=500G ${media}`,
  );
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    `Review: change atime and quota on ${media}`,
  );
  await dialog.getByRole("button", { name: "Back to the form" }).click();
  await expect(dialog.locator('[name="quota"]')).toHaveValue("500G");
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog).toContainText("ran each command");
  // The result reaches the task list on its own.
  const result = page
    .locator('[data-task^="zino-"]')
    .filter({ hasText: `Change atime and quota on ${media}` });
  await expect(result).toHaveAttribute("data-state", "completed");
  await expect(result).toContainText("Zino, account alice");
  await page.keyboard.press("Escape");
  await expect(page.locator('tr[data-property="quota"]')).toContainText(
    "500.0 GiB",
  );
  await expect(page.locator("#edit-atime")).toBeFocused();
  expect(problems).toEqual([]);
});

test("existing files are rewritten, stopped and copied to a new record size", async ({
  page,
}) => {
  const problems = watch(page);
  const path = "/datasets/demo-media/downloads";
  await page.goto(path);
  await page.locator("#more-actions summary").click();
  await page.getByRole("button", { name: "Rewrite files" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs rewrite -r -x /srv/media/downloads",
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    "Started: rewrite the files of demo-media/downloads",
  );
  await dialog.getByRole("link", { name: "Close" }).click();
  // The page behind the dialog shows the work and offers to stop it.
  await expect(page.locator(".job")).toContainText("being rewritten");
  await page.locator(".job").getByRole("button", { name: "Stop" }).click();
  await expect(dialog.locator("h1")).toHaveText("Stopping");
  await dialog.getByRole("link", { name: "Close" }).click();
  const rows = page.locator("[data-task]");
  const row = rows.filter({ hasText: "Rewrite the files of" });
  await expect(row.locator('[data-field="state"]')).toHaveText("cancelled");

  await page.locator("#edit-recordsize").click();
  await dialog.locator('[name="value"]').selectOption("1048576");
  const command = dialog.locator("[data-live-command]");
  await expect(command).toContainText("recordsize=1048576");
  await dialog.getByLabel("Also change existing files").check();
  // Another way to the same goal, which only the review can spell out.
  await expect(command).toBeHidden();
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.locator("h1")).toContainText("Review:");
  await expect(dialog.locator("[data-command]")).toContainText("rsync");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toContainText("Started:");
  await dialog.getByRole("link", { name: "Close" }).click();
  await toggle(page).click();
  const copy = rows.filter({ hasText: "Change the record size of" });
  await expect(copy.locator('[data-field="state"]')).toHaveText("completed", {
    timeout: 20_000,
  });
  await expect(copy).toContainText("demo-media/downloads-old");
  await page.goto(path);
  await expect(page.locator('[data-property="recordsize"]')).toContainText(
    "1.0 MiB",
  );
  await expect(treeLink(page, `${path}-old`)).toBeVisible();
  expect(problems).toEqual([]);
});

test("the menu and a snapshot lead to reviewed actions", async ({
  context,
  page,
}) => {
  const dialog = page.getByRole("dialog");
  const other = await context.newPage();
  await other.goto("/settings");
  await page.goto(photosPath);
  await page.locator("#more-actions summary").click();
  await expect(page.locator('[data-action="key"]')).toContainText(
    "This dataset is not encrypted.",
  );
  await page.getByRole("button", { name: "Destroy" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    "Review: destroy demo-media/photos",
  );
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "Take snapshot" }).click();
  await dialog.locator('[name="name"]').fill("menu");
  await dialog.getByRole("button", { name: "Preview snapshot" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toContainText("Done:");
  // The other open page hears of it without a reload.
  await expect(
    other
      .locator('[data-task^="zino-"][data-state="completed"]')
      .filter({ hasText: "demo-media/photos@menu" }),
  ).toContainText("Zino, account alice");
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: /^Snapshots/ }).click();
  await page
    .getByRole("link", { name: "demo-media/photos@menu", exact: true })
    .click();
  await dialog.getByText("Clone", { exact: true }).click();
  await dialog.locator('[name="target"]').fill("demo-media/from-menu");
  await dialog.getByRole("button", { name: "Preview clone" }).click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs clone -- demo-media/photos@menu demo-media/from-menu",
  );
});

test("selected snapshots are reviewed together in the dialog", async ({
  page,
}) => {
  const problems = watch(page);
  const dialog = page.getByRole("dialog");
  await page.goto("/datasets/demo-media/homes/sam?tab=snapshots");
  const rows = page.locator('[data-section="snapshots"] tbody tr');
  await expect(rows).toHaveCount(7);
  const destroy = page.getByRole("button", { name: "Destroy selected" });
  await destroy.click();
  await expect(dialog.getByRole("alert")).toContainText(
    "Tick at least one snapshot",
  );
  await page.keyboard.press("Escape");
  await page.getByLabel("Select daily-2026-12-12").check();
  await page.getByLabel("Select daily-2026-12-13").check();
  await destroy.click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs destroy -- 'demo-media/homes/sam@daily-2026-12-12,daily-2026-12-13'",
  );
  await expect(dialog.locator("ul[data-state]")).toContainText(
    "Estimated space reclaimed",
  );
  await dialog.locator('[name="confirm"]').fill("demo-media/homes/sam");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    "Done: destroy 2 snapshots of demo-media/homes/sam",
  );
  await page.keyboard.press("Escape");
  await expect(rows).toHaveCount(5);
  expect(problems).toEqual([]);
});

test("maintenance opens in the dialog and refreshes the pool page", async ({
  page,
}) => {
  const problems = watch(page);
  const dialog = page.getByRole("dialog");
  await page.goto("/pools/demo-backup");
  await page.getByRole("button", { name: "Start scrub" }).click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zpool scrub -- demo-backup",
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: Start scrub");
  await dialog.getByRole("link", { name: "Close" }).click();
  const pause = page.locator("main").getByRole("button", {
    name: "Pause scrub",
  });
  await expect(pause).toBeVisible();
  // Leave the pool as the other tests expect it.
  await page
    .locator("main")
    .getByRole("button", { name: "Stop scrub" })
    .click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: Stop scrub");
  // The load of a device appears once it was sampled.
  await page.goto("/pools/demo-media");
  await expect
    .poll(async () => {
      await page.reload();
      return page.locator('tr[data-vdev="sda"] .activity path').count();
    })
    .toBe(1);
  expect(problems).toEqual([]);
});

test("closing the dialog cancels a review but not Apply", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  const slow = async (path, action) => {
    let release;
    const gate = new Promise((resolve) => (release = resolve));
    await page.route(
      path,
      async (route) => {
        await gate;
        await route.continue().catch(() => {});
      },
      { times: 1 },
    );
    const sent = page.waitForRequest(path);
    await action();
    await sent;
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    return release;
  };
  const fill = async (name) => {
    await page.getByRole("link", { name: "Create dataset" }).click();
    await dialog.locator('[name="name"]').fill(name);
  };
  const preview = () =>
    dialog.getByRole("button", { name: "Preview creation" }).click();
  await page.goto("/datasets/demo-media/exchange");
  await fill("dropped");
  const drop = await slow("**/changes/create", preview);
  drop();
  // The next dialog shows only its own content.
  await fill("kept");
  await expect(dialog.locator('[name="name"]')).toHaveValue("kept");
  await preview();
  await expect(dialog.getByRole("button", { name: "Apply" })).toBeVisible();
  const finish = await slow("**/changes/apply", () =>
    dialog.getByRole("button", { name: "Apply" }).click(),
  );
  const kept = page.locator(
    '#tree a[href="/datasets/demo-media/exchange/kept"]',
  );
  await expect(kept).toHaveCount(0);
  finish();
  await expect(dialog).toContainText("read the result back");
  await page.keyboard.press("Escape");
  await expect(kept).toBeVisible();
});

test("hidden tabs leave connections for the visible one", async ({
  context,
}) => {
  const setHidden = (page, hidden) =>
    page.evaluate((value) => {
      Object.defineProperty(document, "hidden", {
        configurable: true,
        value,
      });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
  const pages = [];
  for (let i = 0; i < 7; i += 1) {
    const page = await context.newPage();
    await page.goto("/", { timeout: 10_000 });
    await expect(page.locator("[data-stream]")).toHaveText("Live.");
    await setHidden(page, true);
    pages.push(page);
  }
  const [first] = pages;
  await setHidden(first, false);
  await expect(first.locator("[data-stream]")).toHaveText("Live.");
  await expect(
    first.locator('[data-metrics][data-stale="false"]'),
  ).toBeVisible();
});

test("without scripts the same creation completes on full pages", async ({
  browser,
}, { repeatEachIndex }) => {
  const child = `plain-${repeatEachIndex}`;
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto("/datasets/demo-media/exchange");
  await page.getByRole("link", { name: "Create dataset" }).click();
  await page.locator('[name="name"]').fill(child);
  await page.getByRole("button", { name: "Backups" }).click();
  await expect(page.locator('[name="name"]')).toHaveValue(child);
  await expect(page.locator('[name="compression"]')).toHaveValue("zstd");
  await page.getByRole("button", { name: "Preview creation" }).click();
  await expect(page.locator("[data-command]")).toHaveText(
    `/usr/sbin/zfs create -o compression=zstd -- demo-media/exchange/${child}`,
  );
  await page.getByRole("button", { name: "Apply" }).click();
  await page.getByRole("link", { name: "Open dataset" }).click();
  await expect(page).toHaveURL(`/datasets/demo-media/exchange/${child}`);
  // Branches fold and unavailable actions explain themselves natively.
  await page.locator('[data-branch="demo-media/homes"] summary').click();
  await expect(treeLink(page, "/datasets/demo-media/homes/alex")).toBeHidden();
  await page.locator("#more-actions summary").click();
  await expect(page.getByText("This dataset is not encrypted.")).toBeVisible();
  await context.close();
});

test("the tree resizes by keyboard and never widens a narrow page", async ({
  page,
}) => {
  await page.goto(photosPath);
  const tree = page.locator("#tree");
  const handle = page.getByRole("separator", { name: "Tree width" });
  const before = (await tree.boundingBox()).width;
  await handle.press("ArrowRight");
  await expect
    .poll(async () => (await tree.boundingBox()).width)
    .toBe(before + 16);
  await page.getByRole("link", { name: "Snapshots" }).click();
  await expect(page).toHaveURL(`${photosPath}?tab=snapshots`);
  await page.reload();
  expect((await tree.boundingBox()).width).toBe(before + 16);
  await page.setViewportSize({ width: 400, height: 800 });
  for (const path of ["/", photosPath, `${photosPath}?tab=snapshots`]) {
    await page.goto(path);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
      path,
    ).toBe(400);
  }
  await page.getByText("Storage", { exact: true }).click();
  await expect(page.getByRole("link", { name: "Dashboard" })).toBeVisible();
});

// Every page and one dialog, in both appearances and on a narrow screen.
for (const [appearance, width] of [
  ["light", 1280],
  ["dark", 1280],
  ["light", 400],
]) {
  test(`axe finds no barriers in ${appearance} at ${width} pixels`, async ({
    browser,
  }) => {
    const rules = readFileSync(process.env.ZINO_AXE, "utf8");
    const page = await browser.newPage({
      colorScheme: appearance,
      // Tall enough that nothing is half covered by a scrolling edge.
      viewport: { width, height: 1600 },
    });
    const barriers = async (name) => {
      await page.evaluate(rules);
      const found = await page.evaluate(async () => {
        const { violations } = await window.axe.run(document, {
          runOnly: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"],
        });
        return violations.map((v) => [v.id, v.nodes.map((n) => n.html)]);
      });
      expect.soft(found, name).toEqual([]);
    };
    for (const path of [
      "/",
      "/settings",
      "/history",
      "/pools/demo-media",
      "/pools/demo-backup",
      photosPath,
      `${photosPath}?tab=snapshots`,
      "/datasets/demo-media/private",
      "/snapshots/demo-media/photos@daily",
      "/changes/create?dataset=demo-media",
      "/changes/property?dataset=demo-media/photos&property=quota",
      "/changes/snapshot?dataset=demo-media",
    ]) {
      await page.goto(path);
      await barriers(path);
    }
    await page.goto(photosPath);
    await page.locator("#more-actions summary").click();
    await barriers("menu");
    await page.getByRole("button", { name: "Destroy" }).click();
    await expect(page.getByRole("dialog").locator("h1")).toBeVisible();
    await barriers("dialog");
    await page.close();
  });
}

// Views that no other test changes. Update the images with --update-snapshots.
for (const appearance of ["light", "dark"]) {
  test(`pages look as reviewed in ${appearance}`, async ({ browser }) => {
    const context = await browser.newContext({
      colorScheme: appearance,
      viewport: { width: 1280, height: 900 },
    });
    const page = await context.newPage();
    const matches = (part, name) =>
      expect.soft(part).toHaveScreenshot(`${name}-${appearance}.png`, {
        mask: [page.locator("time")],
      });
    await page.goto("/settings");
    await matches(page.locator("main"), "settings");
    await page.goto("/datasets/demo-media/library");
    await matches(page.locator("main"), "dataset");
    await page.locator("#edit-recordsize").click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.locator("h1")).toBeVisible();
    await matches(dialog, "property");
    await context.clearCookies();
    await page.goto("/login");
    // The name of the machine that runs the test is not part of the look.
    await page.evaluate(() => {
      document.querySelector(".host").textContent = "nas";
      document.querySelector("h1").textContent = "Sign in to nas";
    });
    await matches(page, "sign-in");
    await context.close();
  });
}
