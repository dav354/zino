const { test, expect } = require("@playwright/test");

test("demo stays synthetic without a login or a session", async ({ page }) => {
  await page.goto("/?source=live");
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  await expect(page.locator("form, input, button")).toHaveCount(0);
  await expect(page.locator("tbody tr")).toHaveCount(2);
  const response = await page.request.get("/api/v1/pools?source=live");
  expect(response.status()).toBe(200);
  const body = await response.json();
  expect(body.source).toBe("demo");
  expect(body.observed_at).toBeNull();
  expect(body.pools.map((p) => p.name)).toEqual(["demo-media", "demo-backup"]);
  for (const pool of body.pools) {
    const row = page.locator(`tr[data-pool="${pool.name}"]`);
    await expect(row).toHaveAttribute("data-guid", pool.guid);
    await expect(row.locator('[data-field="health"]')).toHaveText(pool.health);
    await expect(row.locator('[data-field="size_bytes"]')).toHaveAttribute(
      "data-bytes",
      String(pool.size_bytes),
    );
  }
  const inventory = await (
    await page.request.get("/api/v1/inventory?source=live")
  ).json();
  expect(inventory.source).toBe("demo");
  expect(inventory.pools.data).toEqual(body.pools);
  expect((await page.request.get("/login")).status()).toBe(404);
  expect((await page.request.post("/api/v1/pools")).status()).toBe(405);
  await page.reload();
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  expect(await page.context().cookies()).toEqual([]);
});
