// The upgrade of pools with old features, on the real pools and compatibility files of the guest.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const heading = (page) => page.locator("h1");
const main = (page) => page.locator("main");
const names = async (page) => {
  const lines = await page.locator("[data-state] li").allTextContents();
  return lines.map((line) => line.trim().split(":")[0]).sort();
};

// Only `zpool set` enables this one.
const upgradable = (features) =>
  Object.keys(features)
    .filter((name) => features[name] === "disabled")
    .filter((name) => name !== "dynamic_gang_header")
    .sort();

async function review(page, pool) {
  await page.goto(`/pools/${pool}`);
  await page.locator("#more-actions summary").click();
  await page.getByRole("button", { name: "Upgrade pool" }).click();
}

async function apply(page, pool) {
  await page.getByLabel(/^Type/).fill(pool);
  await page.getByRole("button", { name: "Apply" }).click();
}

test("a pool gets exactly the features that the review names", async ({
  browser,
}) => {
  test.setTimeout(300_000);
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await signIn(page);
  const before = step("look").cli;
  const missing = upgradable(before.old);
  expect(missing).toEqual(
    expect.arrayContaining(["block_cloning", "fast_dedup", "head_errlog"]),
  );

  await review(page, "old");
  await expect(heading(page)).toHaveText("Review: Upgrade pool");
  expect(await names(page)).toEqual(missing);
  await expect(main(page)).toContainText("This cannot be undone.");
  await expect(main(page)).toContainText(
    /The pool then needs OpenZFS 2\.[34] or later\./,
  );
  await expect(main(page)).not.toContainText("This host starts from the pool");
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zpool upgrade old",
  );

  // Another name runs nothing.
  await apply(page, "half");
  await expect(page.locator("[data-reason]")).toHaveAttribute(
    "data-reason",
    "name_mismatch",
  );

  // A feature enabled in a shell meanwhile: a new review with the rest, and nothing ran.
  step("enable");
  await apply(page, "old");
  await expect(page.locator("[data-reason]")).toHaveAttribute(
    "data-reason",
    "changed",
  );
  const rest = missing.filter((name) => name !== "block_cloning");
  expect(await names(page)).toEqual(rest);
  expect(upgradable(step("look").cli.old)).toEqual(rest);

  // A second review of the same state, left open.
  const other = await context.newPage();
  await review(other, "old");

  await apply(page, "old");
  await expect(heading(page)).toHaveText("Done: Upgrade pool");
  expect(await names(page)).toEqual(rest);
  const after = step("look").cli;
  expect(upgradable(after.old)).toEqual([]);
  expect(after.plain).toEqual(before.plain);

  // The second time nothing runs, neither from the open review nor from the page.
  await apply(other, "old");
  await expect(main(other)).toContainText("already has every feature");
  await page.goto("/pools/old");
  await expect(heading(page)).toHaveText("old");
  await expect(page.locator('[data-action="upgrade"]')).toHaveCount(0);
  const again = step("again").cli.again;
  expect(again.exit).toBe(0);
  expect(again.out).toContain("already has all");
});

test("an upgrade that fails says what is enabled, and others are not run", async ({
  browser,
}) => {
  test.setTimeout(300_000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);

  await review(page, "half");
  await apply(page, "half");
  await expect(heading(page)).toHaveText("Not done: Upgrade pool");
  await expect(page.locator("[data-reason]")).toHaveAttribute(
    "data-reason",
    "command_failed",
  );
  expect(await names(page)).toEqual(["head_errlog"]);
  for (const place of [
    main(page),
    page.getByRole("region", { name: "Tasks" }),
  ]) {
    await expect(place.locator("[data-native]")).toHaveText(
      "cannot set property for 'half': out of space",
    );
  }
  expect(step("look").cli.half.head_errlog).not.toBe("disabled");
  // A new review shows the rest.
  await review(page, "half");
  expect(await names(page)).not.toContain("head_errlog");

  // `bootfs` without another pool that has `/boot`.
  await review(page, "boot");
  await expect(main(page)).toContainText("This host starts from the pool.");

  // The helper was not started for this one.
  await review(page, "plain");
  await expect(page.locator("[data-reason]")).toHaveAttribute(
    "data-reason",
    "upgrade_not_granted",
  );
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);
});
