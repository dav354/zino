// Long device names and large pools, on a NAS of their own.
const { test, expect } = require("@playwright/test");
const { choose, reset } = require("../settings");
const barriers = require("../axe");
const { expectReadable } = require("../contrast");

test.use({
  baseURL: async ({ baseURL }, use) => {
    const url = new URL(baseURL);
    url.port = Number(url.port) + 1000;
    await use(url.origin);
  },
  storageState: { cookies: [], origins: [] },
});

test.beforeEach(async ({ page }) => {
  await page.request.post("/login", {
    form: { user: "alice", password: "correct" },
  });
});

const excess = (e) => e.scrollWidth - e.clientWidth;

test("groups of a large pool fold and keep the choice", async ({ page }) => {
  await page.goto("/pools/rack");
  const table = page.locator('[data-section="topology"]');
  const group = (name) => table.getByRole("button", { name, exact: true });
  const disk = (name) => table.getByRole("link", { name, exact: true });
  await expect(page.locator(".groups li")).toHaveCount(51);
  // The third group holds the failed and the missing disk.
  await expect(group("raidz2-3")).toHaveAttribute("aria-expanded", "true");
  await expect(disk("ZL2200140")).toBeVisible();
  await expect(disk("sda")).toBeHidden();
  await group("raidz2-0").press("Enter");
  await expect(disk("sda")).toBeVisible();
  await group("raidz2-3").click();
  await expect(disk("ZL2200140")).toBeHidden();

  // Sorting orders the disks inside a group and unfolds nothing.
  const device = table.getByRole("button", { name: "Device" });
  await device.click();
  await device.click();
  const shown = table.locator("tbody tr:not([hidden]) td:first-child");
  const names = await shown.evaluateAll((cells) =>
    cells.map((cell) => cell.innerText.trim().split(/\s/)[0]),
  );
  const at = names.indexOf("raidz2-0");
  expect(names.slice(at, at + 7)).toEqual([
    "raidz2-0",
    "sdf",
    "sde",
    "sdd",
    "sdc",
    "sdb",
    "sda",
  ]);
  expect(names).not.toContain("ZL2200140");

  // A refresh, another page and a reload keep it.
  const refreshed = page.waitForResponse((r) =>
    r.url().endsWith("/pools/rack"),
  );
  await page.getByRole("link", { name: "Refresh" }).click();
  await refreshed;
  await expect(disk("sda")).toBeVisible();
  await expect(disk("ZL2200140")).toBeHidden();
  await page.getByRole("link", { name: "ids", exact: true }).first().click();
  await expect(page.locator("h1")).toContainText("ids");
  await page.goBack();
  await expect(disk("sda")).toBeVisible();
  await expect(disk("ZL2200140")).toBeHidden();
  await page.reload();
  await expect(group("raidz2-0")).toHaveAttribute("aria-expanded", "true");
  await expect(disk("ZL2200140")).toBeHidden();
});

test("long device names stay short and lead to all of the name", async ({
  page,
}) => {
  const full = "ata-WDC_WD40EFRX-68N32N0_WD-WCC7K4EF5GH6";
  await page.goto("/pools/ids");
  const table = page.locator('[data-section="topology"]');
  await expect(table.locator(`tr[data-vdev="${full}"]`)).toContainText(
    "UNAVAIL",
  );
  await expect(table).not.toContainText("ata-");
  await table.getByRole("link", { name: "WD-WCC7K4EF5GH6" }).click();
  await expect(page.locator("h1")).toContainText("WD-WCC7K4EF5GH6");
  await expect(page.getByText(full, { exact: true })).toBeVisible();
});

test("every column of long devices fits and stays readable", async ({
  page,
}) => {
  for (const [width, paths] of [
    [900, ["/pools/ids", "/pools/rack"]],
    [400, ["/pools/ids", "/pools/rack", "/pools/ids/disks/3101"]],
  ]) {
    await page.setViewportSize({ width, height: 800 });
    for (const path of paths) {
      await page.goto(path);
      if (width === 900)
        expect(await page.locator("main").evaluate(excess), path).toBe(0);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
        `${path} at ${width}`,
      ).toBe(width);
    }
  }
  await page.setViewportSize({ width: 1280, height: 2400 });
  for (const theme of ["light", "dark"]) {
    await page.goto("/settings");
    await choose(page, "Theme", theme);
    await page.goto("/pools/rack");
    await expectReadable(page, theme);
    for (const path of ["/pools/rack", "/pools/ids", "/pools/ids/disks/3101"]) {
      await page.goto(path);
      await barriers(page, `${path} ${theme}`);
    }
  }
  await reset(page);
});

test("without scripts every group is open", async ({ browser, baseURL }) => {
  const context = await browser.newContext({
    baseURL,
    javaScriptEnabled: false,
  });
  await context.request.post("/login", {
    form: { user: "alice", password: "correct" },
  });
  const page = await context.newPage();
  await page.goto("/pools/rack");
  const table = page.locator('[data-section="topology"]');
  await expect(table.getByRole("link")).toHaveCount(51);
  await expect(table.getByRole("link", { name: "sda" }).first()).toBeVisible();
  await expect(table.getByRole("button")).toHaveCount(0);
  await context.close();
});
