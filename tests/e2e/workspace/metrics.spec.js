// The live readings of the dashboard, on the invented NAS.
const { test, expect } = require("@playwright/test");

const photosPath = "/datasets/demo-media/photos";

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
  // The lower half has its own extent, but both share one scale.
  const axis = (chart) =>
    load.locator(`[data-chart="${chart}"] .chart text[text-anchor="end"]`);
  await expect(axis("Network")).toHaveText(["64 MiB/s", "0", "16 MiB/s"]);
  const heights = await axis("Network").evaluateAll((texts) =>
    texts.map((text) => Number(text.getAttribute("y"))),
  );
  const [above, below] = [heights[1] - heights[0], heights[2] - heights[1]];
  expect(above / below).toBeCloseTo(4, 1);
  // Devices unfold inside the same chart, with one color each.
  const disks = load.locator('[data-chart="Disks"]');
  const lines = disks.locator("path.average");
  await expect(lines).toHaveCount(2);
  await load.getByRole("button", { name: /^\d+ interfaces?$/ }).press("Enter");
  await expect(load.locator('[data-device="eth0"] td')).toHaveText([
    /^4\d\.\d MiB\/s$/,
    /^[23]\.\d MiB\/s$/,
  ]);
  // Unfolded devices are compared, so the halves are equal again.
  await expect(axis("Network")).toHaveText(["64 MiB/s", "0", "64 MiB/s"]);
  const unfold = load.getByRole("button", { name: /^\d+ disks$/ });
  await unfold.click();
  await expect(load.locator(".chart svg")).toHaveCount(4);
  const count = await disks.locator('[aria-pressed="true"]').count();
  await expect(lines).toHaveCount(2 * count);
  // A volume repeats the traffic of the disks.
  await expect(disks.locator('[data-device="zd0"]')).toHaveCount(0);
  const disk = disks.locator('[data-device="sda"]');
  const name = disk.getByRole("button");
  await expect(name).toHaveClass("key device-1");
  await expect(name).toHaveText("sda");
  await expect(name).toHaveAttribute("aria-pressed", "true");
  await name.press("Enter");
  await expect(name).toHaveAttribute("aria-pressed", "false");
  await expect(lines).toHaveCount(2 * count - 2);
  await expect(name).toBeFocused();
  // The choice of the charts stays for this tab.
  await page.reload();
  await expect(disk).toBeVisible();
  await unfold.click();
  await expect(disk).toHaveCount(0);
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
  // Moving across a gap must not recreate the curves. A new reading may, so find them here.
  const kept = await page.locator('[data-chart="CPU"]').evaluate((chart) => {
    const path = chart.querySelector("path.average");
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

test("the axis of rates follows the largest value shown", async ({ page }) => {
  const steady = (value) => {
    const values = Array(120).fill(value);
    return { average: values, peak: values, mean: value };
  };
  let rates = {};
  await page.route("**/api/v1/metrics/history/*", (route) =>
    route.fulfill({
      json: {
        step_seconds: 30,
        end: 1797000000,
        series: Object.fromEntries(
          Object.entries(rates).map(([name, value]) => [name, steady(value)]),
        ),
      },
    }),
  );
  const load = page.getByRole("region", { name: "Host load" });
  const axis = (chart) =>
    load.locator(`[data-chart="${chart}"] .chart text[text-anchor="end"]`);
  const KiB = 1024;
  // An idle link stays flat, small rates are readable, and large ones fit.
  rates = { net_receive: 60, net_send: 10, disk_read: 9 * KiB };
  await page.goto("/");
  await expect(axis("Network")).toHaveText(["4 KiB/s", "0", "4 KiB/s"]);
  await expect(axis("Disks")).toHaveText(["16 KiB/s", "0", "4 KiB/s"]);
  await expect(axis("CPU").first()).toHaveText("100 %");
  rates = {
    net_receive: 300 * KiB * KiB,
    net_send: 20 * KiB,
    "net_receive:eth0": 300 * KiB * KiB,
    "net_send:eth0": 20 * KiB,
  };
  await load.getByRole("button", { name: "Week" }).click();
  await expect(axis("Network")).toHaveText(["512 MiB/s", "0", "128 MiB/s"]);
  // Only the devices that are switched on count.
  await load.getByRole("button", { name: /^\d+ interfaces?$/ }).click();
  await expect(axis("Network").first()).toHaveText("512 MiB/s");
  await load.locator('[data-device="eth0"]').getByRole("button").click();
  await expect(axis("Network")).toHaveText(["4 KiB/s", "0", "4 KiB/s"]);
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
