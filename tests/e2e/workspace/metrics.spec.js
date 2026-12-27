// The live readings of the host, a pool and a disk, on the invented NAS.
const { test, expect } = require("@playwright/test");

const photosPath = "/datasets/demo-media/photos";

test("the dashboard shows the host load from one stream", async ({ page }) => {
  const streams = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/metrics")) streams.push(page.url());
  });
  await page.goto(photosPath);
  await page.goto("/");
  const load = page.getByRole("region", { name: "Host load" });
  await expect(load.locator("[data-metrics-status]")).toHaveText(
    /^Measured since .+, \d\d:\d\d\.$/,
  );
  await expect(load).toHaveAttribute("data-stale", "false");
  const memory = load.locator('[data-chart="Memory"]');
  await expect(memory).toContainText("14.0 GiB free");
  await expect(memory).toContainText("ARC limit 16.0 GiB");
  await expect(memory).toContainText("ARC hits 97.4 %");
  const now = (series) => load.locator(`[data-series="${series}"]`);
  await expect(now("arc")).toHaveText("12.0 GiB");
  await expect(now("other")).toHaveText("6.0 GiB");
  await expect(now("cpu")).toHaveText(/^2[23]\.\d %$/);
  await expect(now("disk_read")).toHaveText(/^4[23]\d\.\d MiB\/s$/);
  await expect(load.locator('[data-chart="Disks"]')).toContainText(
    "pressure 6.2 %",
  );
  await expect(load.locator(".chart svg")).toHaveCount(4);
  await expect(load).not.toContainText("Average");
  const axis = (chart) =>
    load.locator(`[data-chart="${chart}"] .chart text[text-anchor="end"]`);
  await expect(axis("Network")).toHaveText(["64 MiB/s", "32 MiB/s", "0"]);
  // Devices unfold inside the same chart, with one color each.
  const disks = load.locator('[data-chart="Disks"]');
  const lines = disks.locator("path.average");
  await expect(lines).toHaveCount(2);
  await load.getByRole("button", { name: /^\d+ interfaces?$/ }).press("Enter");
  await expect(load.locator('[data-device="eth0"] td')).toHaveText([
    /^4\d\.\d MiB\/s$/,
    /^[23]\.\d MiB\/s$/,
  ]);
  // Each device has one color, so its second series runs downwards.
  await expect(axis("Network")).toHaveText([
    "64 MiB/s",
    "32 MiB/s",
    "0",
    "32 MiB/s",
    "64 MiB/s",
  ]);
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
  const readings = load.locator(".cursor text");
  await expect(load.locator(".chart svg")).toHaveCount(4);
  await expect(readings).toHaveCount(0);
  const plot = load.locator('[data-chart="Memory"] .chart');
  await plot.hover();
  await expect(readings).toHaveText([
    /^\d\d:\d\d · Busy /,
    /^\d\d:\d\d · ARC .+ · Other /,
    /^\d\d:\d\d · Read .+ · Write /,
    /^\d\d:\d\d · Receive .+ · Send /,
  ]);
  const times = await readings.allTextContents();
  expect(new Set(times.map((text) => text.slice(0, 5))).size).toBe(1);
  await page.mouse.move(0, 0);
  await expect(readings).toHaveCount(0);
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
  await expect(status).toHaveText(/^Measured since .+, \d\d:\d\d\.$/);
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
  await expect(page.locator("[data-metrics-status]")).toHaveText("");
});

test("the time before the first reading is not drawn as zero", async ({
  page,
}) => {
  const values = Array(120).fill(null).fill(20, 60);
  const end = 1797000000;
  const history = {
    step_seconds: 30,
    end,
    since: end - 59 * 30,
    series: { cpu: { average: values, peak: values, mean: 20 } },
  };
  await page.route("**/api/v1/metrics/history/*", (route) =>
    route.fulfill({ json: history }),
  );
  await page.goto("/");
  const cpu = page.locator('[data-chart="CPU"]');
  await expect(cpu).toContainText("Not measured");
  const right = (part) =>
    cpu.locator(part).evaluate((e) => {
      const { x, width } = e.getBBox();
      return [x, x + width];
    });
  const [, covered] = await right("rect");
  const [begin] = await right("path.average");
  expect(covered).toBeCloseTo(begin, 0);
  history.since = end - 30 * 86400;
  await page.reload();
  await expect(cpu.locator("svg")).toBeVisible();
  await expect(cpu.locator("rect")).toHaveCount(0);
});

test("the charts fill the window without hiding anything", async ({ page }) => {
  const heights = async (width, height) => {
    await page.setViewportSize({ width, height });
    await expect(page.locator("main tr[data-pool]").last()).toBeVisible();
    return page
      .locator(".chart")
      .evaluateAll((all) => all.map((chart) => chart.clientHeight));
  };
  await page.goto("/");
  await expect(page.locator(".chart svg")).toHaveCount(4);
  const free = () =>
    page.locator("main").evaluate((e) => e.scrollHeight - e.clientHeight);
  const [low] = await heights(1634, 600);
  expect(await free()).toBeGreaterThan(0);
  const [high] = await heights(1634, 1400);
  expect(await free()).toBe(0);
  expect(high).toBeGreaterThan(low + 50);
  // Shrinking works as well, and a very tall window does not stretch them further.
  expect((await heights(1634, 600))[0]).toBe(low);
  expect((await heights(1634, 3000))[0]).toBeLessThan(400);
  expect((await heights(1100, 971)).at(-1)).toBe(low);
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
  await expect(axis("Network")).toHaveText(["4 KiB/s", "2 KiB/s", "0"]);
  await expect(axis("Disks")).toHaveText(["16 KiB/s", "8 KiB/s", "0"]);
  await expect(axis("CPU").first()).toHaveText("100 %");
  rates = {
    net_receive: 300 * KiB * KiB,
    net_send: 20 * KiB,
    "net_receive:eth0": 300 * KiB * KiB,
    "net_send:eth0": 20 * KiB,
  };
  await load.getByRole("button", { name: "Week" }).click();
  await expect(axis("Network")).toHaveText(["512 MiB/s", "256 MiB/s", "0"]);
  // Only the devices that are switched on count.
  await load.getByRole("button", { name: /^\d+ interfaces?$/ }).click();
  await expect(axis("Network").first()).toHaveText("512 MiB/s");
  await load.locator('[data-device="eth0"]').getByRole("button").click();
  await expect(axis("Network")).toHaveText([
    "4 KiB/s",
    "2 KiB/s",
    "0",
    "2 KiB/s",
    "4 KiB/s",
  ]);
});

test("the dashboard names what needs attention", async ({ page }) => {
  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "Needs attention" }),
  ).toBeVisible();
  const problem = (text) =>
    page.locator("[data-problem]").filter({ hasText: text });
  const pool = problem("demo-backup is DEGRADED");
  await expect(pool).toContainText("sdf is FAULTED");
  await expect(pool).toContainText("mirror-0 has no redundancy left");
  // The first page asks the disks and shows their answer without a reload.
  const disk = problem("sda in demo-media has SMART findings");
  await expect(disk).toContainText("Check the backups and plan to replace it.");
  const cell = page.locator('[data-pool="demo-media"] [data-field="disks"]');
  await expect(cell).toContainText("7 online, 1 with SMART findings");
  await disk.getByRole("link", { name: "Open disk" }).click();
  await expect(page).toHaveURL("/pools/demo-media/disks/3001");
  await expect(page.locator("main")).toContainText("Plan a replacement.");
  await page.goto("/");
  await pool.getByRole("link", { name: "Open pool" }).click();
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
  await expect(page.getByText("The charts need JavaScript.")).toBeVisible();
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
  await expect(chart("Memory")).toContainText("ARC unavailable (denied)");
  await expect(chart("Memory")).toContainText(
    "pressure unavailable (unavailable)",
  );
  await expect(load.locator('[data-series="cpu"]')).toHaveText("no data");
  await expect(chart("Disks")).toContainText("unavailable (timed out)");
  await expect(
    load.getByRole("button", { name: /disk|interface/ }),
  ).toHaveCount(0);
  await expect(load).toHaveAttribute("data-stale", "true");
  await expect(load.locator("[data-metrics-status]")).toContainText(
    /Values from 19 Dec( 2026)? \d\d:\d\d are stale\./,
  );
  await expect(chart("Disks")).toContainText("pressure 1.0 %");
  await expect(page.locator("[data-tasks] [data-stream]")).toHaveText("Live.");
});

test("a pool and a disk show only their own load", async ({ page }) => {
  const asked = [];
  page.on("request", (r) => {
    const url = new URL(r.url());
    if (url.pathname.includes("/metrics/history/")) asked.push(url.search);
  });
  await page.goto("/pools/demo-media");
  const load = page.getByRole("region", { name: "Load" });
  const chart = load.locator('[data-chart="Throughput"]');
  await expect(chart.locator("path.average")).toHaveCount(2);
  // The four data disks read; the others have no load.
  await expect(load.locator('[data-series="disk_read"]')).toHaveText(
    /^4[23]\d\.\d MiB\/s$/,
  );
  await expect(chart).not.toContainText("peak");
  expect(asked[0]).toMatch(/^\?devices=.*sda/);
  expect(asked[0]).not.toContain("sde");
  await load.getByRole("button", { name: "4 disks" }).click();
  await expect(chart.locator("tr[data-device]")).toHaveCount(4);
  await page.goto("/pools/demo-media/disks/3001");
  await expect(load.locator(".chart svg")).toHaveCount(2);
  await expect(load.locator('[data-series="busy"]')).toHaveText(/ %$/);
  await expect(load.locator('[data-chart="Throughput"]')).toContainText("peak");
  expect(asked.at(-1)).toBe("?devices=sda");
  await expect(page.locator("[data-record] path")).toHaveAttribute(
    "d",
    /^M[^M]+M[^M]+$/,
  );
});

test("temperatures follow without a reload", async ({ page }) => {
  let answer;
  const gate = new Promise((resolve) => (answer = resolve));
  let asked = 0;
  await page.route("**/api/v1/temperatures", async (route) => {
    asked++;
    await gate;
    await route.fulfill({
      json: {
        celsius: { "demo-media": { 3001: 38, 3003: 44 } },
        findings: { "demo-media": [] },
      },
    });
  });
  // As on the first visit, when the server knows none yet.
  await page.route("/pools/demo-media", async (route) => {
    const response = await route.fetch();
    const body = (await response.text())
      .replace('data-temperatures="false"', 'data-temperatures="true"')
      .replaceAll(/\d+( to \d+)? °C/g, "");
    await route.fulfill({ response, body });
  });
  await page.goto("/pools/demo-media");
  const cell = page.locator('[data-celsius="demo-media/3001"]');
  await expect(page.locator('tr[data-vdev="sda"]')).toBeVisible();
  await expect(cell).toHaveText("");
  answer();
  await expect(cell).toHaveText("38 °C");
  await expect(page.locator('[data-celsius="demo-media"]')).toHaveText(
    "38 to 44 °C",
  );
  await expect(page.locator('[data-celsius="demo-media/3002"]')).toHaveText("");
  expect(asked).toBe(1);
});

test("the heading of the load keeps to one line where it fits", async ({
  page,
}) => {
  const heading = page.locator("[data-metrics] .heading");
  const space = () =>
    heading.evaluate((box) => {
      const outer = box.getBoundingClientRect();
      const text = document.createRange();
      text.selectNodeContents(box.querySelector("h2"));
      return {
        height: outer.height,
        above: text.getBoundingClientRect().top - outer.top,
        below:
          outer.bottom - box.lastElementChild.getBoundingClientRect().bottom,
      };
    });
  await page.goto("/pools/demo-media");
  await expect(page.locator("[data-metrics-status]")).toHaveText(/^Measured/);
  await page.setViewportSize({ width: 1634, height: 900 });
  const one = await space();
  expect(one.height).toBe(28);
  for (const width of [1100, 1180, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    expect(await space(), `${width}`).toEqual(one);
  }
  await page.setViewportSize({ width: 390, height: 844 });
  const two = await space();
  expect(two.height).toBeGreaterThan(one.height);
  expect(two.above).toBeCloseTo(one.above);
  expect(two.below).toBeCloseTo(one.below);
});
