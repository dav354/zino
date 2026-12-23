// A native write outlives its helper and keeps the next helper from writing (ADR 0035).
const { test, expect } = require("@playwright/test");
const { previewSnapshot, signIn, step } = require("./guest");

const photos = "tank/media/photos";

for (const way of ["ctrl-c", "close", "kill"]) {
  test(`a write survives a helper stopped by ${way}`, async ({ browser }) => {
    test.setTimeout(120000);
    const page = await browser.newPage({ javaScriptEnabled: false });
    await signIn(page);
    const problem = page.locator("[data-reason]");
    const apply = page.getByRole("button", { name: "Apply" });
    await page.goto(`/datasets/${photos}`);
    await previewSnapshot(page, `slow-${way}`, false);
    await expect(apply).toBeVisible();
    const answered = page.waitForResponse("**/changes/apply");
    await apply.click({ noWaitAfter: true });
    step(way);
    await answered;
    await expect(problem).toHaveAttribute("data-reason", "unknown_outcome");

    // Planning only reads, so it works while the write is still running.
    await page.goto(`/datasets/${photos}`);
    await previewSnapshot(page, "second", false);
    await apply.click();
    await expect(problem).toHaveAttribute("data-reason", "busy");

    const { datasets } = step("release").snapshots;
    expect(datasets).toHaveProperty([`${photos}@slow-${way}`]);
    expect(datasets).not.toHaveProperty([`${photos}@second`]);
    await page.close();
  });
}
