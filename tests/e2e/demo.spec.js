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

test("every demo view stays marked while navigating", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("link", { name: "demo-backup" }).first().click();
  await expect(page).toHaveURL(/\/pools\/demo-backup$/);
  await expect(page.locator('tr[data-vdev="sdf"]')).toContainText("FAULTED");
  await page.getByRole("link", { name: "photos" }).click();
  await expect(page).toHaveURL(/\/datasets\/demo-media\/photos$/);
  await expect(
    page.locator('tr[data-property="compression"] [data-field="source"]'),
  ).toHaveText("Inherited from demo-media");
  for (const path of ["/", "/pools/demo-backup", "/datasets/demo-media/vm"]) {
    await page.goto(path);
    await expect(page.getByText("Demo · synthetic data")).toBeVisible();
    await expect(page.locator("form, input, button")).toHaveCount(0);
  }
});
