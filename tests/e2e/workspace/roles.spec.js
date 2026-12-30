// The sign-in of the installed service with its two roles, on an invented NAS of its own.
const { test, expect } = require("@playwright/test");
const { choose, reset } = require("../settings");

const port = Number(process.env.ZINO_NAS_PORT || "18082") + 2000;
test.use({
  baseURL: `http://127.0.0.1:${port}`,
  storageState: { cookies: [], origins: [] },
});

async function signIn(page, user, password = "correct") {
  await page.goto("/login");
  await expect(page.locator("#account")).toContainText("sudo or zino-viewer");
  await page.getByLabel("User name").fill(user);
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
}

const changes = (page) =>
  page.locator(
    'form[method="post"]:not([action="/logout"], [action="/host/favorite"]), a[href^="/changes/"], a[href^="/host/"], a[href^="/schedules/"], a[href^="/shares/nfs/"], [data-edit], .field',
  );

test("a viewer looks around without a way to change something", async ({
  page,
}) => {
  await signIn(page, "vera");
  await expect(page).toHaveURL(/\/$/);
  await expect(page.locator("header .mode")).toHaveText("read-only");
  for (const path of [
    "/pools/demo-media",
    "/datasets/demo-media/photos",
    "/datasets/demo-media/photos?tab=snapshots",
    "/shares",
    "/shares/nfs",
    "/accounts",
    "/host",
    "/schedules",
    "/datasets/demo-media/homes?tab=schedules",
  ]) {
    await page.goto(path);
    await expect(page.locator("main :is(h1, h2)").first()).toBeVisible();
    // The live task list arrives later and brings none either.
    await expect(page.locator("[data-stream]")).toHaveText("Live.");
    await expect(changes(page)).toHaveCount(0);
  }
  // How Zino looks is up to each person.
  await page.goto("/host");
  await page.getByRole("button", { name: "Favorite zfs_arc_max" }).click();
  await expect(page.locator('[data-section="favorites"]')).toBeVisible();
  await page.goto("/settings");
  await choose(page, "Theme", "nord");
  await reset(page);
  // The same browser with a forged form.
  const forged = await page.request.post("/changes/snapshot", {
    form: { dataset: "demo-media/photos", name: "forged" },
  });
  expect(forged.status()).toBe(403);
  const selfTests = await page.request.post("/schedules/self-tests", {
    form: { pool: "demo-media", work: "long", when: "off" },
  });
  expect(selfTests.status()).toBe(403);
  expect(await forged.text()).toBe("Your account may only look.\n");
});

test("an administrator changes something under the own name", async ({
  page,
}) => {
  await signIn(page, "ada");
  await expect(page.locator("header .mode")).toHaveCount(0);
  await page.goto("/changes/snapshot?dataset=demo-media/photos");
  await page.locator('input[name="name"]').fill("by-ada");
  await page.getByRole("button", { name: "Preview snapshot" }).click();
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1").last()).toContainText("Done:");
  await page.goto("/");
  const row = page.locator("#task-list tr").filter({ hasText: "@by-ada" });
  await expect(row.locator('[data-field="actor"]')).toHaveText("ada");
});

test("every refusal reads the same", async ({ page }) => {
  for (const [user, password] of [
    ["ada", "wrong"],
    ["oscar", "correct"],
    ["locked", "correct"],
    ["nobody-here", "correct"],
  ]) {
    await signIn(page, user, password);
    await expect(page.getByRole("alert")).toHaveText("Sign-in failed.");
    await expect(page).toHaveURL(/\/login$/);
  }
});
