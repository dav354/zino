// Layout, accessibility and the reviewed images, on the invented NAS.
const { test, expect } = require("@playwright/test");
const barriers = require("../axe");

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
  for (const path of [
    "/",
    "/host",
    "/schedules",
    "/shares",
    photosPath,
    `${photosPath}?tab=snapshots`,
  ]) {
    await page.goto(path);
    expect(await page.locator("main").evaluate(excess), path).toBe(0);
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
  for (const width of [768, 900, 1024, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    for (const path of [
      "/",
      "/pools/demo-media",
      "/shares",
      "/accounts",
      "/host",
      "/schedules",
    ]) {
      await page.goto(path);
      expect(
        await page.locator("main").evaluate(excess),
        `${path} at ${width}`,
      ).toBe(0);
    }
  }
  // On a phone the table scrolls, but no value covers the next one.
  await page.setViewportSize({ width: 400, height: 800 });
  await page.goto("/");
  expect(
    await page
      .locator("main tr[data-pool] td:nth-child(3)")
      .last()
      .evaluate(excess),
  ).toBe(0);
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
    const page = await browser.newPage({
      colorScheme: appearance,
      // Tall enough that nothing is half covered by a scrolling edge.
      viewport: { width, height: 1600 },
    });
    for (const path of [
      "/",
      "/settings",
      "/shares",
      "/shares/add",
      "/accounts",
      "/schedules",
      "/host",
      "/shares/nfs",
      "/shares/nfs/change?name=vers4.2",
      "/host/change?name=zfs_txg_timeout",
      "/accounts/change?action=join&group=family",
      "/history",
      "/pools/demo-media",
      "/pools/demo-backup",
      photosPath,
      `${photosPath}?tab=snapshots`,
      `${photosPath}?tab=sharing`,
      "/datasets/demo-media/homes?tab=schedules",
      "/shares/export?dataset=demo-media/photos",
      "/shares/directory?dataset=demo-media/photos",
      "/shares/smb?dataset=demo-media/photos",
      "/changes/permissions?dataset=demo-media/photos",
      "/datasets/demo-media/private",
      "/snapshots/demo-media/photos@daily",
      "/changes/create?dataset=demo-media",
      "/changes/property?dataset=demo-media/photos&property=quota",
      "/changes/snapshot?dataset=demo-media",
    ]) {
      await page.goto(path);
      await barriers(page, path);
    }
    await page.goto("/host");
    await page.locator("#value-zfs_txg_timeout-edit").click();
    const field = page.locator("#value-zfs_txg_timeout-field");
    await field.fill("many");
    await field.press("Enter");
    await expect(page.locator(".value").getByRole("alert")).toBeVisible();
    await barriers(page, "a refused value in its cell");
    await page.goto("/changes/create?dataset=demo-media&share=inbox");
    await expect(page.locator('[name="access:alex"]')).toBeVisible();
    await barriers(page, "permissions and shares");
    await page.goto(photosPath);
    await page.locator("#more-actions summary").click();
    await barriers(page, "menu");
    await page.getByRole("button", { name: "Destroy" }).click();
    await expect(page.getByRole("dialog").locator("h1")).toBeVisible();
    await barriers(page, "dialog");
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
    const matches = (part, name, moving = []) =>
      expect.soft(part).toHaveScreenshot(`${name}-${appearance}.png`, {
        mask: [page.locator("time"), ...moving],
      });
    // These say how long ago something was, and draw what was measured.
    const moving = [
      page.locator('[data-field="scan"], dd:nth-of-type(3)'),
      page.locator("[data-about], .chart, .legend, .activity"),
      page.locator("[data-metrics-status], [data-celsius], .activity + td"),
    ];
    for (const [path, name] of [
      ["/", "dashboard"],
      ["/pools/demo-media", "pool"],
      ["/pools/demo-backup", "pool-degraded"],
    ]) {
      await page.goto(path);
      await expect(page.locator(".chart svg").first()).toBeVisible();
      if (path === "/")
        await page.evaluate(() => {
          // A mask is as wide as its text, which depends on the host and on earlier tests.
          const fixed = {
            h1: "nas",
            "[data-about]": "Debian",
            '[data-field="scan"]': "7 days ago",
          };
          for (const [part, text] of Object.entries(fixed))
            for (const found of document.querySelectorAll(part))
              found.textContent = text;
          const oneLine = new CSSStyleSheet();
          oneLine.replaceSync(
            ".legend { height: 1lh; overflow: hidden } .more { visibility: hidden }",
          );
          document.adoptedStyleSheets.push(oneLine);
        });
      // The columns are as wide as these texts.
      await page.locator("[data-metrics-status]").evaluateAll((lines) => {
        for (const line of lines) {
          // A copy, because the charts write into the original with each reading.
          const copy = line.cloneNode();
          copy.textContent = "Measured since 30 Dec, 12:00.";
          line.replaceWith(copy);
        }
      });
      await page.locator("[data-schedule] time").evaluateAll((times) => {
        for (const time of times) time.textContent = "today, 12:00";
      });
      await matches(page.locator("main"), name, moving);
    }
    await page.goto("/settings");
    await matches(page.locator("main"), "settings");
    await page.goto("/shares");
    // The clients arrive after the page.
    await expect(
      page.locator('[data-section="nfs-clients"] tbody tr'),
    ).toHaveCount(2);
    await page.evaluate(() => {
      const host = document.querySelector(".host").textContent;
      for (const address of document.querySelectorAll(".address"))
        address.textContent = address.textContent.replace(host, "nas");
    });
    await matches(page.locator("main"), "shares");
    await page.goto("/datasets/demo-media/library");
    await matches(page.locator("main"), "dataset");
    await page.locator("#edit-recordsize").click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.locator("h1")).toBeVisible();
    await matches(dialog, "property");
    await page.goto(`${photosPath}?tab=sharing`);
    await page.locator("#action-export").click();
    await dialog.locator('[name="write"]').fill("10.20.0.15");
    await expect(dialog.locator("[data-live-command]")).toContainText("(rw,");
    await matches(dialog, "export");
    await page.goto("/datasets/demo-media/downloads?tab=sharing");
    await page.locator("#action-smb").click();
    await dialog.getByLabel("alex").selectOption("write");
    await expect(dialog.locator("[data-live-command]")).toContainText("alex");
    await matches(dialog, "smb");
    await page.goto("/changes/create?dataset=demo-media&share=inbox");
    // Tall enough to show all of it above the tasks, whose progress moves.
    await page.setViewportSize({ width: 1280, height: 1800 });
    await matches(page.locator("main form"), "create");
    await page.setViewportSize({ width: 1280, height: 900 });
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
