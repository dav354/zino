// What maintains the invented NAS by itself, and the change of a timer. Its tasks stay in the
// panel, so this file runs after panel.spec.js.
const { test, expect } = require("@playwright/test");

test("schedules are found from the tree, the pool and the dataset", async ({
  page,
}) => {
  const table = page.locator('main [data-section="schedules"]');
  await page.goto("/");
  await page.locator("#tree").getByRole("link", { name: "Schedules" }).click();
  await expect(page).toHaveURL(/\/schedules$/);
  await expect(page.locator("h1")).toHaveText("Schedules");
  await expect(
    page.locator("#tree").getByRole("link", { name: "Schedules" }),
  ).toHaveAttribute("aria-current", "page");
  const failed = table.locator('[data-schedule="usb-disk.timer"]');
  await expect(failed).toContainText("failed");
  await expect(failed).toContainText("Pool not imported");
  await expect(failed).toContainText("External");
  await expect(
    table.locator("tbody").locator("button, form, input"),
  ).toHaveCount(0);

  await table.getByRole("link", { name: "demo-backup", exact: true }).click();
  await expect(page).toHaveURL(/\/pools\/demo-backup$/);
  await expect(table.locator("tbody tr")).toHaveCount(2);

  await page.goto("/datasets/demo-media/homes/alex");
  await page
    .getByRole("navigation", { name: "Dataset", exact: true })
    .getByRole("link", { name: "Schedules" })
    .click();
  await expect(page).toHaveURL(/tab=schedules$/);
  await expect(table.locator("tbody tr")).toHaveCount(1);
  await expect(table).toContainText("demo-media/homes and everything below");
  await page.goto("/datasets/demo-media/library?tab=schedules");
  await expect(page.locator("[data-lacking]")).toHaveText(
    "No schedule takes snapshots of this dataset.",
  );
});

test("a pool goes from cron to a timer and back", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  const button = (name) => dialog.getByRole("button", { name });
  const table = page.locator('main [data-section="schedules"]');
  const cron = table.locator('[data-schedule="/etc/cron.d/zfsutils-linux"]');
  const timer = table.locator(
    '[data-schedule="zfs-scrub-monthly@demo-media.timer"]',
  );
  const choose = async (when) => {
    await page.locator("#add-schedule > summary").click();
    await page
      .locator("#add-schedule")
      .getByRole("link", { name: "Scrub" })
      .click();
    await dialog.getByLabel("When").fill(when);
    await button("Review").click();
  };
  const apply = async () => {
    await button("Apply").click();
    await expect(dialog.locator("h1")).toHaveText(
      "Done: change scrub schedule",
    );
    await dialog.getByRole("link", { name: "Close" }).click();
  };
  await page.goto("/pools/demo-media");
  await expect(cron).toHaveCount(1);
  await choose("monthly");
  await expect(dialog.locator("[data-state]")).toContainText(
    "its first run starts within an hour",
  );
  await expect(dialog.locator("[data-command]")).toContainText(
    "periodic-scrub=disable demo-media",
  );
  await apply();
  await expect(timer).toContainText("not run yet");
  await expect(cron).toHaveCount(0);

  await choose("cron");
  await apply();
  await expect(cron).toHaveCount(1);
  await expect(timer).toHaveCount(0);

  // A row leads to the same form, on the page of the pool and in the list of all.
  const change = cron.getByRole("link", { name: "Change Scrub of demo-media" });
  await expect(change).toHaveText("Scrub");
  await change.click();
  await expect(dialog.getByLabel("When")).toHaveValue("cron");
  await page.goto("/schedules");
  await change.click();
  await expect(dialog.getByLabel("When")).toHaveValue("cron");
});

test("a preset fills the text, and the runs follow what is typed", async ({
  page,
}) => {
  const dialog = page.getByRole("dialog");
  const when = dialog.getByLabel("When");
  const preset = dialog.getByLabel("Preset");
  const runs = dialog.getByRole("region", { name: "Next runs" });
  await page.goto("/pools/demo-backup");
  await page.getByRole("link", { name: "Change Scrub of demo-backup" }).click();
  await expect(when).toHaveValue("monthly");
  await expect(preset).toHaveValue("");
  await expect(runs.getByRole("listitem")).toHaveCount(3);

  await preset.selectOption("Weekly");
  await expect(when).toHaveValue("Sat 03:00");
  await expect(runs).toContainText("Sat *-*-* 03:00:00");
  await when.fill("Mon 04:30");
  await expect(preset).toHaveValue("");
  await expect(runs).toContainText("Mon *-*-* 04:30:00");
  await when.fill("0 3 * * 6");
  await expect(runs).toContainText("looks like a line for cron");
  await when.press("Enter");
  await expect(dialog.getByRole("alert")).toContainText("line for cron");
  await expect(when).toHaveValue("0 3 * * 6");

  await when.fill("daily");
  await expect(runs).toContainText("less than two days apart");
  await when.press("Enter");
  await expect(dialog.locator("[data-dates] li")).toHaveCount(3);
  await expect(dialog.locator("[data-difference]")).toContainText(
    "+ OnCalendar=*-*-* 00:00:00",
  );
  await expect(dialog.getByRole("button", { name: "Apply" })).toBeVisible();
});

test("the menu works by keyboard, and says why a pool has no TRIM", async ({
  page,
}) => {
  const dialog = page.getByRole("dialog");
  const menu = page.locator("#add-schedule");
  await page.goto("/pools/demo-backup");
  await menu.locator("summary").press("Enter");
  await expect(menu.getByRole("link")).toHaveText([
    "Scrub",
    "Short self-test",
    "Long self-test",
  ]);
  await expect(menu).toContainText("No disk of this pool supports TRIM.");

  await page.goto("/schedules");
  await menu.locator("summary").press("Enter");
  await page.keyboard.press("Tab");
  await expect(menu.getByRole("link", { name: "Scrub" })).toBeFocused();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(dialog.locator("option:disabled")).toHaveText(
    "demo-backup: No disk of this pool supports TRIM.",
  );
  await dialog.getByLabel("Pool").selectOption("demo-media");
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(dialog.getByLabel("When")).toHaveValue("weekly");
  await expect(page).toHaveURL(/\/schedules$/);
});

test("the menu works without scripts and in a narrow window", async ({
  browser,
}) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    viewport: { width: 390, height: 800 },
  });
  const page = await context.newPage();
  const menu = page.locator("#add-schedule");
  for (const path of ["/pools/demo-backup", "/schedules"]) {
    await page.goto(path);
    await menu.locator("summary").click();
    const box = await menu.locator("div").boundingBox();
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(390);
  }
  await menu.getByRole("link", { name: "Scrub" }).click();
  await page.getByLabel("Pool").selectOption("demo-backup");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByLabel("When")).toHaveValue("monthly");
  // Without scripts the text decides, and a button shows its runs.
  await expect(page.getByLabel("Preset")).toBeHidden();
  await page.getByLabel("When").fill("Sat 03:00");
  await page.getByRole("button", { name: "Show next runs" }).click();
  await expect(page.locator("[data-dates]")).toContainText(
    "Sat *-*-* 03:00:00",
  );
  await expect(page.getByLabel("When")).toHaveValue("Sat 03:00");
  await page.getByRole("button", { name: "Review" }).click();
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/bin/systemctl daemon-reload",
  );
  await context.close();
});

test("each self-test of a pool is a schedule of its own", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  const button = (name) => dialog.getByRole("button", { name });
  const row = (work) =>
    page.locator(`main [data-schedule="zino-selftest-${work}@*.timer"]`);
  const runs = dialog.getByLabel("Next runs");
  const done = async (work) => {
    await button("Apply").click();
    await expect(dialog.locator("h1")).toHaveText(
      `Done: change ${work} self-test`,
    );
    await dialog.getByRole("link", { name: "Close" }).click();
  };
  const add = async (name) => {
    await page.goto("/pools/demo-media");
    await page.locator("#add-schedule > summary").click();
    await page
      .locator("#add-schedule")
      .getByRole("link", { name, exact: true })
      .click();
    await expect(dialog.locator("h1")).toHaveText(name);
  };
  await add("Long self-test");
  await expect(dialog.locator("[data-smartd]")).toContainText(
    "smartd already plans self-tests",
  );
  await expect(
    dialog.locator('[data-section="self-tests"] tbody tr'),
  ).toHaveCount(7);
  await dialog.getByLabel("Preset").selectOption("Every three months");
  await expect(dialog.getByLabel("When")).toHaveValue("*-01,04,07,10-15 00:00");
  await expect(runs).toContainText("*-01,04,07,10-15 00:00:00");
  await dialog.getByLabel("When").fill("Sat 03:99");
  await expect(runs).toContainText("does not understand this time");
  await dialog.getByLabel("Preset").selectOption("Monthly");
  await expect(runs).toContainText("*-*-15 00:00:00");
  await button("Review").click();
  await expect(dialog.locator("[data-difference]")).toHaveCount(2);
  await expect(dialog.locator("[data-state]")).toContainText(
    "cannot test themselves: nvme-Invented_disk_EXAMPLE1008",
  );
  await expect(dialog.locator("[data-command]")).toContainText(
    String.raw`'zino-selftest-long@ata\x2dInvented_disk_EXAMPLE1000.timer'`,
  );
  await done("long");
  await expect(row("long")).toContainText("monthly, on 6 of 7 disks");
  await expect(row("long")).toContainText(
    "the page of each disk shows its tests",
  );
  await expect(row("long")).not.toContainText("External");
  await expect(row("short")).toHaveCount(0);

  // The form warns if it can meet the test that the disks already have.
  await add("Short self-test");
  await expect(runs).toContainText("Mon *-*-01..14,18..31 00:00:00");
  await expect(runs).not.toContainText("Warning");
  await dialog.getByLabel("When").fill("Sat 03:00");
  await expect(dialog.getByLabel("Preset")).toHaveValue("");
  await expect(runs).toContainText(
    "the long test has the time *-*-15 00:00:00, so a short test can begin while a long one runs",
  );
  await dialog.getByLabel("Preset").selectOption({ index: 1 });
  await button("Review").click();
  await done("short");
  await expect(row("short")).toContainText("weekly, on 6 of 7 disks");

  // One time of its own is one more file for each disk, shown once.
  await page.goto("/schedules");
  await row("long")
    .getByRole("link", { name: "Change Long self-test of demo-media" })
    .click();
  await dialog.getByLabel("When").fill("*-*-20 05:00");
  await button("Review").click();
  await expect(dialog.locator("[data-difference]")).toHaveText(
    /\+ OnCalendar=\*-\*-20 05:00:00/,
  );
  await done("long");
  await page.goto("/schedules");
  await expect(row("long")).toContainText("*-*-20 05:00:00");

  // Each ends by itself.
  for (const work of ["long", "short"]) {
    await row(work).getByRole("link", { name: "Change" }).click();
    await dialog.getByLabel("Preset").selectOption("off");
    await button("Review").click();
    await expect(dialog.locator("[data-state]")).toContainText(
      "No other disk uses the unit files",
    );
    await done(work);
    await expect(row(work)).toHaveCount(0);
    await expect(row("short")).toHaveCount(work === "long" ? 1 : 0);
  }
});

test("a self-test fits into a narrow window without scripts", async ({
  browser,
}) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    viewport: { width: 390, height: 800 },
  });
  const page = await context.newPage();
  await page.goto("/schedules/self-tests?work=long");
  await page.getByLabel("Pool").selectOption("demo-backup");
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByLabel("When").fill("Sat 03:00");
  await page.getByRole("button", { name: "Show next runs" }).click();
  await expect(page.locator("[data-dates]")).toContainText(
    "Sat *-*-* 03:00:00",
  );
  await page.getByRole("button", { name: "Review" }).click();
  await expect(page.getByRole("button", { name: "Apply" })).toBeVisible();
  const wide = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(wide).toBeLessThanOrEqual(0);
  await context.close();
});

test("a dataset gets snapshots, keeps fewer of them and ends them", async ({
  page,
}) => {
  const dialog = page.getByRole("dialog");
  const button = (name) => dialog.getByRole("button", { name });
  const row = page.locator('main [data-schedule="zino-snapshots.timer"]');
  const kept = dialog.getByLabel("What is kept");
  const done = async () => {
    await button("Apply").click();
    await expect(dialog.locator("h1")).toHaveText(
      "Done: change snapshot schedule of demo-media/projects",
    );
    await dialog.getByRole("link", { name: "Close" }).click();
  };
  await page.goto("/datasets/demo-media/projects?tab=schedules");
  await page.locator("#add-schedule > summary").click();
  await page
    .locator("#add-schedule")
    .getByRole("link", { name: "Snapshots" })
    .click();
  await expect(dialog.locator("h1")).toHaveText(
    "Snapshots of demo-media/projects",
  );
  await expect(dialog.getByLabel("Keep")).toHaveValue("24h 30d 3m");
  await expect(kept).toContainText("24 hourly, 30 daily and 3 monthly");
  await dialog.getByLabel("Keep").fill("24h 30");
  await expect(kept).toContainText("“30” is not clear");
  await dialog.getByLabel("Preset").selectOption("48h 14d");
  await expect(kept).toContainText("48 hourly and 14 daily");
  await expect(kept).toContainText("Left out");
  await dialog.getByLabel("With everything below").check();
  await expect(kept).toContainText("in all");
  await button("Review").click();
  await expect(dialog.locator("[data-difference]")).toHaveCount(3);
  await expect(dialog.locator("[data-command]")).toContainText(
    "enable --now -- zino-snapshots.timer",
  );
  await done();
  await expect(row).toContainText("keeps 48 hourly and 14 daily");
  await expect(row).toContainText("not run yet");
  await expect(row).not.toContainText("External");

  // Fewer than before deletes snapshots, so it needs the name.
  await row.getByRole("link", { name: "Change Snapshots" }).click();
  await expect(dialog.getByLabel("With everything below")).toBeChecked();
  await dialog.getByLabel("Keep").fill("48h 7d");
  await button("Review").click();
  await expect(dialog.locator("[data-state]")).toContainText(
    "Keeps fewer than before: daily.",
  );
  await dialog.getByLabel(/Type .* to confirm/).fill("demo-media/projects");
  await done();
  await expect(row).toContainText("48 hourly and 7 daily");

  // The policy above covers what is below, and only that one can change.
  await page.goto("/datasets/demo-media/projects/zino?tab=schedules");
  await expect(row).toContainText("demo-media/projects and everything below");
  await page.locator("#add-schedule > summary").click();
  await expect(page.locator('[data-action="add-snapshots"]')).toContainText(
    "The policy of demo-media/projects covers it.",
  );

  await page.goto("/schedules");
  await row.getByRole("link", { name: "Change Snapshots" }).click();
  await dialog.getByLabel("Preset").selectOption("off");
  await button("Review").click();
  await expect(dialog.locator("[data-state]")).toContainText(
    "It was the last policy",
  );
  await done();
  await expect(row).toHaveCount(0);
});

test("snapshots are planned without scripts in a narrow window", async ({
  browser,
}) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    viewport: { width: 390, height: 800 },
  });
  const page = await context.newPage();
  await page.goto("/schedules/snapshots");
  await page.getByLabel("Dataset").selectOption("demo-media/homes");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.locator("[data-others]")).toContainText(
    "the shorter retention wins",
  );
  await page.getByLabel("Keep").fill("7d");
  await page.getByRole("button", { name: "Show what is kept" }).click();
  await expect(page.locator("[data-dates]")).toContainText("Keeps 7 daily.");
  await page.getByRole("button", { name: "Review" }).click();
  await expect(page.getByRole("button", { name: "Apply" })).toBeVisible();
  const wide = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(wide).toBeLessThanOrEqual(0);
  await context.close();
});
