// The parameters of the ZFS module, on the invented NAS.
const { test, expect } = require("@playwright/test");

const rows = '[data-section="parameters"] tbody tr:visible';

test("the search narrows every parameter while typing", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("link", { name: "Host", exact: true }).click();
  await expect(page.locator(rows)).toHaveCount(362);
  const field = page.getByRole("searchbox");
  await field.fill("ARC max");
  const count = page.getByRole("search").getByRole("status");
  // Without scripts it sends the search.
  await expect(page.getByRole("button", { name: "Search" })).toHaveCount(0);
  const found = await page.locator(rows).count();
  expect(found).toBeGreaterThan(0);
  expect(found).toBeLessThan(40);
  await expect(count).toHaveText(`${found} of 362`);
  await expect(page.locator(rows).first()).toContainText(/arc/i);
  // The server finds the same rows.
  await page.goto("/host?search=ARC+max");
  await expect(page.locator(rows)).toHaveCount(found);
  // Sorting keeps what was found.
  const table = page.locator('[data-section="parameters"]');
  await table.getByRole("button", { name: "Running value" }).click();
  await expect(page.locator(rows)).toHaveCount(found);
  await field.fill("");
  await expect(page.locator(rows)).toHaveCount(362);
});

test("the server finds the rows that the script finds", async ({ page }) => {
  const names = () =>
    page
      .locator('[data-section="parameters"] [data-found="true"]')
      .evaluateAll((rows) => rows.map((row) => row.dataset.parameter));
  for (const text of [
    "after a restart",
    "restart arc",
    "zfs_arc_max",
    "zfs.conf 10",
    "fastest scalar",
    "MAXIMUM size",
    "ignored",
    "change",
  ]) {
    await page.goto(`/host?search=${encodeURIComponent(text)}`);
    const server = await names();
    await page.goto("/host");
    await page.getByRole("searchbox").fill(text);
    expect(await names(), text).toEqual(server);
  }
});

test("typing a letter filters the whole list without a noticeable wait", async ({
  page,
}) => {
  await page.goto("/host");
  const spent = await page.getByRole("searchbox").evaluate((field) => {
    const start = performance.now();
    for (const text of ["z", "zf", "zfs", "zfs_a", "zfs_ar", ""]) {
      field.value = text;
      field.dispatchEvent(new Event("input", { bubbles: true }));
      document.body.getBoundingClientRect();
    }
    return (performance.now() - start) / 6;
  });
  expect(spent).toBeLessThan(100);
});

for (const width of [1634, 1600, 400])
  test(`rows with a saved value are as low as the others at ${width} pixels`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 971 });
    await page.goto("/host");
    const heights = await page
      .locator('[data-section="parameters"] tr:has([data-saved])')
      .evaluateAll((rows) => rows.map((row) => row.offsetHeight));
    const low = await page
      .locator('[data-parameter="brt_zap_default_bs"]')
      .evaluate((row) => row.offsetHeight);
    expect(heights).toEqual(Array(5).fill(low));
    const excess = (main) => main.scrollWidth - main.clientWidth;
    expect(await page.locator("main").evaluate(excess)).toBe(0);
  });

test("the limits of the ARC are two fields with a unit", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  await page.goto("/host");
  await page.getByRole("link", { name: "Change ARC limits" }).click();
  await expect(dialog.getByLabel("Maximum")).toHaveValue("512M");
  await dialog.getByLabel("Maximum").fill("8");
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await expect(dialog.getByRole("note")).toContainText("while it runs");
  await dialog.getByRole("link", { name: "Close" }).click();
  await page.getByRole("button", { name: "Discard" }).click();
  await expect(page).toHaveURL("/host");
  await expect(page.getByRole("button", { name: "Discard" })).toHaveCount(0);
});

for (const javaScriptEnabled of [true, false])
  test(`an ARC limit is a share of the memory ${javaScriptEnabled ? "with" : "without"} scripts`, async ({
    browser,
  }) => {
    const context = await browser.newContext({ javaScriptEnabled });
    const page = await context.newPage();
    await page.goto("/host/arc");
    await page.getByLabel("Maximum").fill("50%");
    await page.getByRole("button", { name: "Save in the draft" }).click();
    await expect(page.locator("h1")).toHaveText("Saved in the draft");
    await page.goto("/host/arc");
    await expect(page.getByLabel("Maximum")).toHaveValue("50%");
    await page.getByRole("button", { name: "Review" }).click();
    await expect(page.locator("ul[data-state]")).toContainText(
      "(3.0 GiB, 50 % of memory)",
    );
    await page.goto("/host");
    await page.getByRole("button", { name: "Discard" }).click();
    await expect(page.getByRole("button", { name: "Discard" })).toHaveCount(0);
    await context.close();
  });
