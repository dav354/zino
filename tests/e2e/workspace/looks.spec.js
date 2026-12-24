// Layout, accessibility and the reviewed images, on the invented NAS.
const { readFileSync } = require("node:fs");
const { test, expect } = require("@playwright/test");

const photosPath = "/datasets/demo-media/photos";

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
  // Beside a wide tree the two parts of the page stand below each other.
  await page.goto(photosPath);
  for (let step = 0; step < 16; step++) await handle.press("ArrowRight");
  const excess = (main) => main.scrollWidth - main.clientWidth;
  expect(await page.locator("main").evaluate(excess)).toBe(0);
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

test("tables show every column beside the tree", async ({ page }) => {
  const excess = (e) => e.scrollWidth - e.clientWidth;
  await page.setViewportSize({ width: 900, height: 800 });
  for (const path of ["/", "/pools/demo-media"]) {
    await page.goto(path);
    expect(await page.locator("main").evaluate(excess), path).toBe(0);
  }
  // On a phone the table scrolls, but no value covers the next one.
  await page.setViewportSize({ width: 400, height: 800 });
  await page.goto("/");
  expect(await page.locator(".usage").last().evaluate(excess)).toBe(0);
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
