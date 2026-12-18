// Healthy pool summary and access contract, checked against an independent guest reading.
const fs = require("node:fs");
const { test, expect } = require("@playwright/test");

const user = process.env.ZFSUI_USER;
const password = process.env.ZFSUI_PASSWORD;

// `zpool list -jp` run as root in the guest; byte counts stay decimal strings.
const reference = JSON.parse(
  fs.readFileSync(process.env.ZFSUI_REFERENCE, "utf8"),
);
const pools = Object.values(reference.pools).map((pool) => ({
  guid: pool.pool_guid,
  name: pool.name,
  health: pool.properties.health.value,
  size_bytes: pool.properties.size.value,
  allocated_bytes: pool.properties.allocated.value,
  free_bytes: pool.properties.free.value,
}));
const byteFields = ["size_bytes", "allocated_bytes", "free_bytes"];

// Same rule as the server: binary units with one decimal.
function iec(text) {
  const bytes = Number(text);
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(1)} ${units[unit]}`;
}

async function signIn(page) {
  await page.goto("/login");
  await page.getByLabel(/Password for/).fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).toHaveURL(/\/$/);
}

test.describe.configure({ mode: "serial" });

test("the guest reports one healthy pool", () => {
  expect(pools).toHaveLength(1);
  expect(pools[0]).toMatchObject({ name: "tank", health: "ONLINE" });
});

test("anonymous visitors see only the sign-in form", async ({ page }) => {
  await page.goto("/");
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByLabel(`Password for ${user}`)).toBeVisible();
  await expect(page.locator("body")).not.toContainText("tank");
  for (const path of ["/api/v1/pools", "/api/v1/inventory"]) {
    const api = await page.request.get(path);
    expect(api.status(), path).toBe(401);
    expect(await api.text()).not.toContain("tank");
  }
});

test("a wrong password is refused without a session", async ({ page }) => {
  await page.goto("/login");
  await page.getByLabel(/Password for/).fill(`not-${password}`);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("alert")).toHaveText("Sign-in failed.");
  expect(await page.context().cookies()).toEqual([]);
  expect((await page.request.get("/api/v1/pools")).status()).toBe(401);
});

test("browser, API and guest agree on the pool", async ({ page }) => {
  await signIn(page);
  await expect(page.locator("tbody tr")).toHaveCount(pools.length);
  for (const pool of pools) {
    const row = page.locator(`tr[data-pool="${pool.name}"]`);
    await expect(row).toHaveAttribute("data-guid", pool.guid);
    await expect(row.locator('[data-field="health"]')).toHaveText(pool.health);
    for (const field of byteFields) {
      const cell = row.locator(`[data-field="${field}"]`);
      await expect(cell).toHaveAttribute("data-bytes", pool[field]);
      await expect(cell).toHaveText(iec(pool[field]));
    }
  }
  await expect(page.getByText("read-only")).toBeVisible();
  // The only form is sign-out; there are no storage controls.
  await expect(page.locator("form")).toHaveCount(1);
  await expect(page.getByRole("button")).toHaveText(["Sign out"]);

  const api = await page.request.get("/api/v1/pools");
  expect(api.status()).toBe(200);
  const body = await api.json();
  expect(body.observed_at).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
  const listed = body.pools.map((pool) => ({
    ...pool,
    ...Object.fromEntries(
      byteFields.map((field) => [field, String(pool[field])]),
    ),
  }));
  expect(listed).toEqual(pools);
});

test("the inventory reads every section as the unprivileged user", async ({
  page,
}) => {
  await signIn(page);
  const response = await page.request.get("/api/v1/inventory");
  expect(response.status()).toBe(200);
  const body = await response.json();
  expect(body.source).toBe("live");
  for (const section of [
    "pools",
    "topology",
    "features",
    "datasets",
    "properties",
  ]) {
    expect(body[section], section).toHaveProperty("data");
  }
  expect(body.versions.userland.data).toMatch(/^zfs-/);
  expect(body.versions.module.data).toMatch(/^zfs-kmod-/);
  const [pool] = pools;
  expect(body.pools.data.map((p) => p.guid)).toEqual([pool.guid]);
  expect(body.topology.data[pool.name].guid).toBe(pool.guid);
  expect(body.features.data[pool.guid].name).toBe(pool.name);
  expect(body.datasets.data[pool.name].type).toBe("filesystem");
  expect(body.properties.data[pool.name].guid).toBe(
    body.datasets.data[pool.name].guid,
  );
});

test("the tree leads to pool and dataset details that match the API", async ({
  page,
}) => {
  await signIn(page);
  const inventory = await (await page.request.get("/api/v1/inventory")).json();
  const [pool] = pools;
  await page
    .getByRole("navigation")
    .getByRole("link", { name: pool.name })
    .click();
  await expect(page).toHaveURL(new RegExp(`/pools/${pool.name}$`));
  await expect(page.locator(`dl[data-guid="${pool.guid}"]`)).toBeVisible();
  for (const vdev of Object.values(inventory.topology.data[pool.name].vdevs)) {
    await expect(page.locator(`tr[data-vdev="${vdev.name}"]`)).toContainText(
      vdev.state,
    );
  }
  await page.getByRole("link", { name: "Root dataset properties" }).click();
  const dataset = inventory.datasets.data[pool.name];
  await expect(page.locator("dl[data-dataset]")).toHaveAttribute(
    "data-guid",
    dataset.guid,
  );
  await expect(page.locator('tr[data-property="mounted"]')).toContainText(
    dataset.mounted ? "yes" : "no",
  );
  await expect(
    page.locator('tr[data-property="compression"] [data-field="source"]'),
  ).toHaveText("Default");
  const gone = await page.request.get(`/datasets/${pool.name}/missing`);
  expect(gone.status()).toBe(404);
});

test("write attempts and cross-origin posts are refused", async ({ page }) => {
  await signIn(page);
  for (const [method, path] of [
    ["POST", "/api/v1/pools"],
    ["PUT", "/api/v1/pools"],
    ["DELETE", "/api/v1/pools"],
    ["POST", "/api/v1/pools/tank/scrub"],
    ["POST", "/api/v1/pools/tank/upgrade"],
    ["PATCH", "/api/v1/datasets/tank"],
    ["POST", "/api/v1/inventory"],
  ]) {
    const response = await page.request.fetch(path, {
      method,
      data: "compression=lz4",
    });
    expect([404, 405], `${method} ${path}`).toContain(response.status());
  }
  const crossOrigin = await page.request.post("/logout", {
    headers: { Origin: "http://evil.example" },
  });
  expect(crossOrigin.status()).toBe(403);
  expect((await page.request.get("/api/v1/pools")).status()).toBe(200);
});

test("signing out ends the session", async ({ page }) => {
  await signIn(page);
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page).toHaveURL(/\/login$/);
  expect((await page.request.get("/api/v1/pools")).status()).toBe(401);
});
