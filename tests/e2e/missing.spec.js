// A pool and a disk that were here before a restart of the service.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

test.describe.configure({ mode: "serial" });

let page;

test.beforeAll(async ({ browser }) => {
  page = await browser.newPage();
  await signIn(page);
});

const disk = (name) => page.locator(`[data-vdev^="${name}"]`);

test("nothing is missing while everything is here", async () => {
  await expect(page.locator('tr[data-pool="bay"]')).toBeVisible();
  await expect(page.locator("[data-gone]")).toHaveCount(0);
  await page.goto("/pools/bay");
  await expect(disk("vdd")).toContainText("mirror2");
  await expect(page.locator("[data-remembered]")).toHaveCount(0);
});

test("a pool that a restart did not bring back is named", async () => {
  step("export");
  await signIn(page);
  await expect(page.locator('tr[data-pool="tank"]')).toBeVisible();
  const gone = page.locator("[data-gone]");
  await expect(gone).toHaveCount(1);
  await expect(gone).toContainText("bay is not imported");
});

test("it is the same pool with a new GUID", async () => {
  expect(step("reguid").cli.changed).toBe(true);
  await expect(async () => {
    await page.goto("/");
    await expect(page.locator('tr[data-pool="bay"]')).toBeVisible({
      timeout: 1000,
    });
  }).toPass();
  await expect(page.locator("[data-gone]")).toHaveCount(0);
});

test("a look at the pools wakes no idle disk", async () => {
  const { before, after } = step("look").cli;
  expect(Object.keys(before)).toEqual(["vdc", "vdd"]);
  expect(after).toEqual(before);
});

test("a pulled disk keeps its serial number", async () => {
  step("pull");
  await signIn(page);
  await page.goto("/pools/bay");
  await expect(disk("vdd")).toContainText("mirror2");
  await expect(disk("vdd").locator("[data-remembered]")).toBeVisible();
  await expect(disk("vdc").locator("[data-remembered]")).toHaveCount(0);
  await disk("vdd").getByRole("link").first().click();
  await expect(page.locator("main")).toContainText(
    "serial number zino-mirror2",
  );
  await expect(page.locator("main")).toContainText("The disk does not answer.");
});
