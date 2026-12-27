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
