// The upgrade of a pool of the invented NAS. It cannot be undone, so one test does it all.
const { test, expect } = require("@playwright/test");

test("a pool is upgraded from its menu after its name was typed", async ({
  page,
}) => {
  const dialog = page.getByRole("dialog");
  await page.goto("/pools/demo-media");
  const lacks = page.locator("[data-lacks]");
  await expect(lacks).toContainText("head_errlog");
  await expect(page.locator('[data-feature="feature@fast_dedup"]')).toHaveText(
    /disabled\s+Support for advanced deduplication/,
  );

  await page.locator("#more-actions summary").click();
  await page.getByRole("button", { name: "Upgrade pool" }).click();
  await expect(dialog.locator("h1")).toHaveText("Review: Upgrade pool");
  await expect(dialog.locator("[data-state] li")).toHaveCount(3);
  await expect(dialog).toContainText(
    "The pool then needs OpenZFS 2.3 or later. Earlier releases can no longer import it.",
  );
  const box = await dialog.boundingBox();
  const width = await dialog.evaluate((node) => node.scrollWidth);
  expect(width).toBeLessThanOrEqual(Math.ceil(box.width));

  await dialog.getByLabel(/^Type/).fill("demo");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator('[data-reason="name_mismatch"]')).toBeVisible();
  await dialog.getByLabel(/^Type/).fill("demo-media");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: Upgrade pool");
  await expect(dialog.locator("[data-state] li")).toHaveCount(3);

  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator("main h1")).toContainText("demo-media");
  await expect(lacks).toHaveCount(0);
  await expect(page.locator('[data-action="upgrade"]')).toHaveCount(0);
});
