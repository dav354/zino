// Pools that were here before, on a NAS of their own.
const { test, expect } = require("@playwright/test");
const barriers = require("../axe");

const port = Number(process.env.ZINO_NAS_PORT || "18082") + 3000;
test.use({
  // Tall enough that nothing is half covered by a scrolling edge.
  viewport: { width: 1280, height: 1600 },
  baseURL: `http://127.0.0.1:${port}`,
  storageState: { cookies: [], origins: [] },
});

test.beforeEach(async ({ page }) => {
  await page.request.post("/login", {
    form: { user: "alice", password: "correct" },
  });
});

test("a missing pool stands first and can be set aside", async ({ page }) => {
  await page.goto("/");
  const list = page.locator(".problems > li");
  const missing = page.locator("[data-gone]");
  await expect(missing).toHaveCount(2);
  await expect(list.first()).toContainText("ids is not imported");
  await expect(list.first().locator("time")).toBeVisible();
  await barriers(page, "missing pools");
  for (const width of [400, 768, 1280]) {
    await page.setViewportSize({ width, height: 1600 });
    const excess = (main) => main.scrollWidth - main.clientWidth;
    expect(await page.locator("main").evaluate(excess), `${width}`).toBe(0);
  }

  await page.getByRole("button", { name: "ids is not always here" }).click();
  await expect(missing).toHaveCount(1);
  const away = page.getByRole("list", {
    name: "Pools that are not always here",
  });
  await expect(away).toContainText("ids is not here now");
  await barriers(page, "a pool that is away");

  await page.getByRole("button", { name: "Warn if ids is missing" }).click();
  await expect(missing).toHaveCount(2);
  await expect(away).toHaveCount(0);
  await page.getByRole("button", { name: "Forget rack" }).click();
  await expect(missing).toHaveCount(1);
});

test("a warning is muted by keyboard and comes back on request", async ({
  page,
}) => {
  await page.goto("/");
  const title = "demo-backup is DEGRADED";
  const warning = page.locator("[data-problem]").filter({ hasText: title });
  await warning.getByText("Mute", { exact: true }).press("Enter");
  await expect(warning.getByLabel("For")).toBeVisible();
  await barriers(page, "the form to mute");
  await page.keyboard.press("Escape");
  await expect(warning.getByLabel("For")).toBeHidden();
  await warning.getByText("Mute", { exact: true }).press("Enter");
  await warning.getByLabel("For").selectOption("30 days");
  await warning.getByLabel("Reason").fill("disk ordered");
  await warning.getByLabel("Reason").press("Enter");
  await expect(warning).toHaveCount(0);

  await page.getByText("1 muted warning").press("Enter");
  const muted = page.locator("[data-muted]");
  await expect(muted).toContainText("by alice: disk ordered");
  await barriers(page, "muted warnings");
  await page.setViewportSize({ width: 400, height: 1600 });
  const excess = (main) => main.scrollWidth - main.clientWidth;
  expect(await page.locator("main").evaluate(excess)).toBe(0);
  await muted.getByRole("button", { name: `Warn again: ${title}` }).click();
  await expect(warning).toHaveCount(1);
});

test("a warning is muted without scripts", async ({ browser }) => {
  const context = await browser.newContext({
    baseURL: `http://127.0.0.1:${port}`,
    javaScriptEnabled: false,
  });
  await context.request.post("/login", {
    form: { user: "alice", password: "correct" },
  });
  const page = await context.newPage();
  await page.goto("/");
  const title = "demo-media/private is shared but not mounted";
  const warning = page.locator("[data-problem]").filter({ hasText: title });
  await warning.getByText("Mute", { exact: true }).click();
  await warning.getByRole("button", { name: "Mute this warning" }).click();
  await expect(warning).toHaveCount(0);
  await page.getByText("1 muted warning").click();
  await page.getByRole("button", { name: `Warn again: ${title}` }).click();
  await expect(warning).toHaveCount(1);
  await context.close();
});
