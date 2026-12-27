// Parameters of the ZFS module, on a module that a pool uses.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const button = (page, name) => page.getByRole("button", { name });
const heading = (page) => page.locator("h1");
const main = (page) => page.locator("main");
const timeout = "zfs_txg_timeout";
const MiB = 1 << 20;

async function save(page, name, value) {
  await page.goto(`/host/change?name=${name}`);
  const field = page.locator('[name="value"]');
  if (await field.evaluate((node) => node.matches("select")))
    await field.selectOption(value);
  else await field.fill(value);
  await button(page, "Save in the draft").click();
  await expect(heading(page)).toHaveText("Saved in the draft");
}

async function limits(page, max, min) {
  await page.goto("/host/arc");
  await page.locator('[name="max"]').fill(max);
  await page.locator('[name="min"]').fill(min);
  await button(page, "Save in the draft").click();
  await expect(heading(page)).toHaveText("Saved in the draft");
}

async function review(page) {
  await page.goto("/host");
  await button(page, "Review").click();
  await expect(heading(page)).toHaveText("Review parameters");
}

async function apply(page, result = "Done: change parameters") {
  await review(page);
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText(result);
}

async function discard(page) {
  await page.goto("/host");
  await button(page, "Discard").click();
  await expect(button(page, "Discard")).toHaveCount(0);
}

test.use({ actionTimeout: 40_000 });

test("values are tried, saved and read by the module again", async ({
  browser,
}) => {
  test.setTimeout(400_000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  const first = step("look").cli;
  expect(first.own).toBeNull();
  await page.goto("/host");
  await expect(page.getByRole("link", { name: "spa_config_path" })).toHaveCount(
    0,
  );

  // Every kind of value, and one that waits for a restart.
  const order = "zfs_arc_average_blocksize";
  await save(page, timeout, "15");
  await save(page, "zfs_sha256_impl", "generic");
  await save(page, "zio_taskq_read", "fixed,1,6 null scale null");
  await save(page, order, "16384");
  await apply(page);
  let seen = step("look").cli;
  expect(seen[timeout]).toBe("15");
  expect(seen.zfs_sha256_impl).toContain("[generic]");
  expect(seen.zio_taskq_read).toBe("fixed,1,6 null scale null");
  expect(seen[order]).toBe(first[order]);
  expect(seen.mode).toBe("root:644");
  expect(seen.own.split("\n").slice(1)).toEqual([
    `options zfs ${order}=16384`,
    "options zfs zfs_sha256_impl=generic",
    `options zfs ${timeout}=15`,
    'options zfs zio_taskq_read="fixed,1,6 null scale null"',
    "",
  ]);
  const saved = seen.own;
  seen = step("reload").cli;
  expect(seen[timeout]).toBe("15");
  expect(seen.zfs_sha256_impl).toContain("[generic]");
  expect(seen.zio_taskq_read).toBe("fixed,1,6 null scale null");
  expect(seen[order]).toBe("16384");

  // The module refuses this number, although its form is right.
  await save(page, "spa_slop_shift", "99");
  await save(page, timeout, "20");
  await apply(page, "Not done: change parameters");
  await expect(main(page)).toContainText("spa_slop_shift=99");
  seen = step("look").cli;
  expect([seen[timeout], seen.own]).toEqual(["15", saved]);
  await discard(page);

  // A word that runs, but with which the module would not load, returns and is never saved.
  const raidz = "zfs_vdev_raidz_impl";
  step("word");
  await page.goto(`/host/change?name=${raidz}`);
  await expect(main(page)).toContainText("Running: sse2.");
  await expect(main(page)).toContainText("Not offered: sse2");
  await button(page, "Save in the draft").click();
  await expect(main(page)).toContainText("keeps ZFS from loading");
  await save(page, raidz, "scalar");
  await save(page, "spa_slop_shift", "99");
  await apply(page, "Not done: change parameters");
  seen = step("look").cli;
  expect([seen[raidz], seen.own]).toEqual([
    expect.stringContaining("[sse2]"),
    saved,
  ]);
  await discard(page);
  await save(page, raidz, "scalar");
  await apply(page);
  expect(step("reload").cli[raidz]).toContain("[scalar]");

  // Both limits below the former ones, then above, each first with a value that is refused.
  for (const [max, min] of [
    ["0.125", "0.0625"],
    ["1", "0.5"],
  ]) {
    const before = step("look").cli;
    await limits(page, max, min);
    await save(page, "spa_slop_shift", "99");
    await apply(page, "Not done: change parameters");
    await expect(main(page)).toContainText("The former values are back");
    expect(step("look").cli).toEqual(before);
    await discard(page);
    await limits(page, max, min);
    await apply(page);
    seen = step("look").cli;
    expect([seen.c_max, seen.c_min]).toEqual(
      [max, min].map((gib) => String(Number(gib) * 1024 * MiB)),
    );
  }

  // Not above the minimum in use, and below 32 MiB: ZFS ignores both, as Zino says before.
  const full = step("look").cli;
  for (const [max, min, name] of [
    ["0.5", "0.5", "zfs_arc_max"],
    ["1", "0.03", "zfs_arc_min"],
  ]) {
    await limits(page, max, min);
    await expect(main(page)).toContainText(
      `ZFS ignores this ${name} while it runs`,
    );
    await apply(page);
    seen = step("look").cli;
    expect([seen.c_max, seen.c_min]).toEqual([full.c_max, full.c_min]);
  }
  await limits(page, "1", "0.5");
  await apply(page);

  // More than the host has: saved, but not used.
  await limits(page, "4000", "0.5");
  await expect(main(page)).toContainText(
    "ZFS ignores this zfs_arc_max while it runs",
  );
  await apply(page);
  await expect(main(page)).toContainText("Maximum: 1.0 GiB");
  seen = step("look").cli;
  expect(seen.c_max).toBe(String(1024 * MiB));
  expect(seen.own).toContain(`zfs_arc_max=${4000 * 1024 * MiB}`);

  // A later file wins, which the review says.
  step("later");
  await save(page, timeout, "18");
  await expect(main(page)).toContainText("/etc/modprobe.d/zz.conf sets");
  await apply(page);
  expect(step("reload").cli[timeout]).toBe("7");
  step("later-gone");
  await save(page, timeout, "15");
  await apply(page);

  // Reviewed first, changed by hand afterwards.
  await save(page, timeout, "16");
  await review(page);
  step("by-hand");
  await button(page, "Apply").click();
  await expect(main(page)).toContainText("was changed by hand");
  expect(step("look").cli[timeout]).toBe("15");
  step("by-hand-gone");
  await discard(page);

  step("left-over");
  await save(page, timeout, "17");
  await apply(page);
  seen = step("target").cli;
  expect([seen.target, seen.left, seen[timeout]]).toEqual([
    "untouched\n",
    false,
    "17",
  ]);

  // Killed between two values: the page shows what runs and what is saved.
  await save(page, timeout, "21");
  await save(page, "zio_taskq_read", "fixed,1,5 null scale null");
  await review(page);
  step("slow");
  const applied = button(page, "Apply").click();
  await page.waitForTimeout(1000);
  seen = step("kill").cli;
  await applied;
  await expect(heading(page)).toHaveText("Not done: change parameters");
  expect(seen[timeout]).toBe("21");
  expect(seen.own).toContain(`${timeout}=17`);
  await page.goto("/host");
  const row = page.locator(
    `[data-section="parameters"] [data-parameter="${timeout}"]`,
  );
  await expect(row).toContainText("21");
  await expect(row).toContainText("17 after a restart");
  // The lock is free, and the next helper finishes it.
  await apply(page);
  seen = step("look").cli;
  expect(seen.zio_taskq_read).toBe("fixed,1,5 null scale null");
  expect(seen.own).toContain(`${timeout}=21`);

  // Reset leaves the running value until the restart.
  await page.goto(`/host/change?name=${timeout}`);
  await button(page, "Reset").click();
  await apply(page);
  seen = step("look").cli;
  expect(seen[timeout]).toBe("21");
  expect(seen.own).not.toContain(timeout);

  // Without Zino the file and its values stay.
  const last = step("without-zino").cli;
  expect(last.own).toBe(seen.own);
  expect(last[timeout]).toBe(first[timeout]);
  expect(last.zio_taskq_read).toBe("fixed,1,5 null scale null");
  expect(last.c_min).toBe(String(512 * MiB));

  // The other grants change no parameter.
  await signIn(page);
  await page.goto("/host");
  await expect(main(page)).toContainText("needs `--module-parameters`");
  await expect(page.locator('[href^="/host/change"]')).toHaveCount(0);
});
