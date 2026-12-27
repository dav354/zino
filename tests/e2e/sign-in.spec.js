// Accounts of the host sign in through the helper, each with the role of its groups.
const { test, expect } = require("@playwright/test");
const { password, previewSnapshot, step } = require("./guest");

test.describe.configure({ mode: "serial" });

async function attempt(page, user, word = password) {
  await page.goto("/login");
  await page.getByLabel("User name").fill(user);
  await page.getByLabel("Password").fill(word);
  const started = Date.now();
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.waitForLoadState();
  return started;
}

async function enter(browser, user) {
  const page = await browser.newPage();
  await attempt(page, user);
  await expect(page).toHaveURL(/\/$/);
  await page.goto("/settings");
  await expect(
    page.locator("dt", { hasText: "Signed in as" }).locator("+ dd"),
  ).toHaveText(user);
  return page;
}

async function refused(page, user, word) {
  const started = await attempt(page, user, word);
  await expect(page.getByRole("alert")).toHaveText("Sign-in failed.");
  return Date.now() - started;
}

async function snapshot(page, name, dataset = "tank/media") {
  await previewSnapshot(page, dataset, name, false);
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1").last()).toContainText("Done:");
}

let carol;

test("two grants count, and a wrong one starts nothing", async ({
  browser,
}) => {
  const { cli } = step("wrong-grants");
  expect(cli.unchanged).toBe(true);
  expect(cli.missing.exit).toBe(1);
  expect(cli.missing.err).toContain("--datasets tank/missing is not an");
  expect(cli.invalid.exit).toBe(2);
  expect(cli.unknown.exit).toBe(1);
  expect(cli.unknown.err).toContain("there is no account nobody-here");
  expect(cli.root.exit).toBe(1);
  expect(cli.sudo.exit).toBe(1);
  expect(cli.sudo.err).toContain("sudo: ");
  expect(cli.sudo.out).toBe("");
  const root = await enter(browser, "root");
  for (const [dataset, allowed] of [
    ["tank/media", true],
    ["tank/second", true],
    ["tank/outside", false],
  ]) {
    await root.goto(`/datasets/${dataset}`);
    const change = root.locator('a[href^="/changes/snapshot"]');
    await expect(change).toHaveCount(allowed ? 1 : 0);
  }
  await root.close();
});

test("root and a member of sudo change something under their own names", async ({
  browser,
}) => {
  const root = await enter(browser, "root");
  await snapshot(root, "by-root");
  carol = await enter(browser, "carol");
  await snapshot(carol, "by-carol", "tank/second");
  await carol.goto("/");
  for (const user of ["root", "carol"]) {
    const row = carol
      .locator("#task-list tr")
      .filter({ hasText: `@by-${user}` });
    await expect(row.locator('[data-field="actor"]')).toHaveText(user);
  }
  await root.close();
});

test("a viewer reads everything and changes nothing", async ({ browser }) => {
  const page = await enter(browser, "vera");
  await expect(page.locator("header .mode")).toHaveText("read-only");
  for (const path of [
    "/pools/tank",
    "/datasets/tank/media",
    "/snapshots/tank/second@by-carol",
  ]) {
    await page.goto(path);
    await expect(page.locator("h1")).toBeVisible();
    await expect(
      page.locator('form[method="post"]:not([action="/logout"])'),
    ).toHaveCount(0);
    await expect(page.locator('a[href^="/changes/"]')).toHaveCount(0);
  }
  const forged = await page.request.post("/changes/snapshot", {
    form: { dataset: "tank/media", name: "forged" },
  });
  expect(forged.status()).toBe(403);
  await page.close();
});

test("everybody else gets the same refusal after the same time", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const times = {};
  for (const user of [
    "alice",
    "zino",
    "locked",
    "expired",
    "renew",
    "nobody-here",
  ])
    times[user] = await refused(page, user);
  times.wrong = await refused(page, "carol", "not the password");
  for (const [user, time] of Object.entries(times)) {
    // Two seconds of the guest, whose clock chrony may run up to a twelfth faster after boot.
    expect(time, user).toBeGreaterThanOrEqual(1800);
    expect(time, user).toBeLessThan(3500);
  }
});

test("a lost group counts from the next sign-in", async ({ page }) => {
  step("demote");
  await snapshot(carol, "still-carol");
  await refused(page, "carol");
  await carol.close();
});

test("without a helper nobody signs in, and a read-only one is enough", async ({
  browser,
  page,
}) => {
  step("helper-stop");
  await attempt(page, "root");
  await expect(page.getByRole("alert")).toContainText("Sign-in is unavailable");
  step("helper-ro");
  const root = await enter(browser, "root");
  await root.close();
});
