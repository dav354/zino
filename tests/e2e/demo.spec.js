const { test, expect } = require("@playwright/test");

test("demo stays synthetic without a login or a session", async ({ page }) => {
  await page.goto("/?source=live");
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  await expect(page.locator("form, input, button")).toHaveCount(0);
  await expect(page.locator("main tbody tr")).toHaveCount(2);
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

test("the task panel follows the synthetic scrub on every page", async ({
  page,
}) => {
  const keepalives = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/keepalive")) keepalives.push(r.url());
  });
  for (const path of ["/", "/pools/demo-media", "/datasets/demo-media/vm"]) {
    await page.goto(path);
    const panel = page.getByRole("region", { name: "Tasks" });
    await expect(panel.locator("[data-stream]")).toHaveText("Live.");
    const scrub = panel.locator('tr[data-state="running"]');
    await expect(scrub).toHaveCount(1);
    await expect(scrub.locator('[data-field="target"]')).toHaveText(
      "demo-media",
    );
    await expect(scrub.locator('[data-field="origin"]')).toHaveText("External");
    await expect(scrub.locator('[data-field="actor"]')).toHaveText("unknown");
    await expect(scrub.locator('[data-field="progress"]')).toHaveText(
      /^63\.9 % \(3\.2 TiB of 5\.0 TiB\)$/,
    );
    await expect(
      panel.locator('tr[data-state="completed"] [data-field="origin"]'),
    ).toHaveText("zfs-scrub@demo-backup.service");
    await expect(page.locator("form, input, button")).toHaveCount(0);
  }
  await page.getByRole("link", { name: "History" }).click();
  await expect(page).toHaveURL(/\/history$/);
  await expect(page.locator("tr[data-source]")).toHaveCount(4);
  await expect(page.getByText("Demo · synthetic data")).toBeVisible();
  expect(keepalives).toEqual([]);
});

test("without scripts the panel shows the tasks as of page load", async ({
  browser,
}) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto("/");
  const panel = page.getByRole("region", { name: "Tasks" });
  await expect(panel.locator("[data-stream]")).toHaveText("As of page load.");
  await expect(panel.locator("tbody tr")).toHaveCount(2);
  await expect(
    panel.locator('tr[data-state="running"] [data-field="remaining"]'),
  ).toHaveText("2 h 2 min");
  await context.close();
});
