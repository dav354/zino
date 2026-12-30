// Disks that test themselves by timers of Zino, on a real systemd.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const button = (page, name) => page.getByRole("button", { name });
const heading = (page) => page.locator("h1");
const main = (page) => page.locator("main");
const form = "/schedules/self-tests";
const sata = "ata-QEMU_HARDDISK_zino-ata";
const on = ["active", "enabled"];
const never = ["off", "off"];
// Those of the unit files need no other file.
const usual = ["Mon *-*-01..14,18..31 00:00:00", "*-*-15 00:00:00"];
const off = (state) => !state.includes("active") && !state.includes("enabled");

async function review(page, whose, [short, long]) {
  await page.goto(`${form}?${whose}`);
  // The form for a disk that is gone only offers "off".
  if (whose.startsWith("pool=")) {
    await page.getByLabel(/^\s*Short test/).fill(short);
    await page.getByLabel(/^\s*Long test/).fill(long);
  }
  await button(page, "Review").click();
}

// Pages share a reading for a moment, so a change outside of Zino shows a little later.
async function shows(page, row, ...texts) {
  await expect(async () => {
    await page.goto("/schedules");
    for (const text of texts) {
      await expect(row).toContainText(text, { timeout: 1000 });
    }
  }).toPass({ timeout: 30_000 });
}

const text = (time) => `OnCalendar=\nOnCalendar=${time}\n`;

async function apply(page, result = "Done: change self-tests") {
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText(result);
}

// The helper dies while one of its commands waits.
async function killed(page, hold) {
  step(hold);
  const applied = button(page, "Apply").click();
  await page.waitForTimeout(1000);
  const seen = step("kill").cli;
  await applied;
  await expect(heading(page)).toHaveText("Not done: change self-tests");
  return seen;
}

test.use({ actionTimeout: 60_000 });

test("disks test themselves by what the page says", async ({ browser }) => {
  test.setTimeout(600_000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);

  // Killed between the files, daemon-reload and enable: the same choice goes on.
  await review(page, "pool=drives", usual);
  await expect(main(page)).toContainText(
    "cannot test themselves: nvme-QEMU_NVMe_Ctrl_zino-nvme",
  );
  await review(page, "pool=drives", [usual[0], "Sat 03:00"]);
  let seen = await killed(page, "hold-reload");
  expect([seen.files.length, seen.links]).toEqual([4, []]);
  expect(Object.values(seen.own)).toEqual([
    expect.stringContaining(text("Sat *-*-* 03:00:00")),
  ]);
  await page.goto(`${form}?pool=drives`);
  await expect(main(page)).toContainText("No timer uses the unit files");
  await expect(main(page)).toContainText("off, but a time is left");
  await review(page, "pool=drives", usual);
  seen = await killed(page, "hold-enable");
  expect([seen.files.length, seen.links]).toEqual([4, []]);
  await review(page, "pool=drives", usual);
  await apply(page);
  seen = step("look").cli;
  expect([seen.on, seen.files.length, seen.failed]).toEqual([[on, on], 4, []]);
  expect(Object.keys(seen.next).sort()).toEqual(seen.links);
  expect([seen.when, seen.own]).toEqual([usual, {}]);

  const checked = step("verify").cli;
  console.log(checked.security);
  expect([checked.verify, checked.result]).toEqual([[], "success"]);
  expect(checked.tests).toEqual(["Short offline"]);

  await page.goto("/schedules");
  const row = page.locator('[data-schedule="zino-selftest-*.timer"]');
  await expect(row).toContainText("on 1 of 2 disks");
  await expect(row).toContainText("the page of each disk shows its tests");

  // The disk is gone: the timer stays, its run fails, and "off" leaves nothing red.
  seen = step("pull").cli;
  expect([seen.on, seen.failed.length]).toEqual([[on, on], 1]);
  await shows(page, row, "Disk missing", "failed");
  await review(page, `disk=${sata}`, never);
  seen = await killed(page, "hold-reset");
  expect(seen.on.every(off)).toBe(true);
  expect([seen.files.length, seen.failed.length]).toEqual([4, 1]);
  await shows(page, row, "failed");
  await review(page, `disk=${sata}`, never);
  await apply(page);
  seen = step("look").cli;
  expect([seen.files, seen.links, seen.failed]).toEqual([[], [], []]);
  await page.goto("/schedules");
  await expect(row).toHaveCount(0);

  expect(seen.own).toEqual({});
  step("plug");
  await review(page, "pool=drives", usual);
  await apply(page);
  expect(step("look").cli.on).toEqual([on, on]);

  step("by-hand");
  await review(page, "pool=drives", usual);
  await expect(page.getByRole("alert")).toContainText("by hand");
  step("by-hand-gone");

  // Root and the page take only what systemd takes.
  for (const [time, why] of [
    ["0 3 * * 6", "cron"],
    ["soon", "systemd does not understand"],
    ["*-02-30 03:00", "never comes"],
  ]) {
    await review(page, "pool=drives", [usual[0], time]);
    await expect(page.getByRole("alert")).toContainText(why);
  }

  // Timers that are on get another time, also after a helper that was killed before systemd
  // read the file.
  const long = "*-*-20 05:00:00";
  await review(page, "pool=drives", ["Sat 03:00", "*-*-20 05:00"]);
  await expect(main(page)).toContainText(
    "a short test can begin while a long one runs",
  );
  seen = await killed(page, "hold-reload");
  expect([seen.on, seen.when]).toEqual([[on, on], usual]);
  expect(Object.keys(seen.own)).toHaveLength(2);
  await review(page, "pool=drives", [usual[0], long]);
  await apply(page);
  seen = step("look").cli;
  expect([seen.on, seen.when]).toEqual([
    [on, on],
    [usual[0], long],
  ]);
  expect(Object.values(seen.own)).toEqual([
    expect.stringContaining(text(long)),
  ]);

  // A file changed by hand stays.
  seen = step("time-by-hand").cli;
  await review(page, "pool=drives", usual);
  await expect(page.getByRole("alert")).toContainText("changed by hand");
  expect(step("look").cli.own).toEqual(seen.own);
  step("time-by-hand-gone");

  // Many disks with every character that a name may have.
  expect(step("many").cli.links).toHaveLength(2);
  await review(page, "pool=many", usual);
  step("mask");
  // The review is outdated by now, and the next one cannot be carried out.
  await button(page, "Apply").click();
  await expect(page.getByRole("alert")).toBeVisible();
  await apply(page, "Not done: change self-tests");
  expect(step("look-many").cli.links).toHaveLength(2);
  step("unmask");
  step("refuse");
  await review(page, "pool=many", usual);
  await apply(page, "Not done: change self-tests");
  expect(step("look-many").cli.links).toHaveLength(2 + 46);
  step("refuse-gone");
  await review(page, "pool=many", never);
  await apply(page);

  // Another pool has other times, and each timer needs a file for that.
  const many = ["*-*-08 04:00:00", "*-*-22 04:00:00"];
  await review(page, "pool=many", many);
  let started = Date.now();
  await apply(page);
  const enabled = Date.now() - started;
  seen = step("look-many").cli;
  expect(seen.on.every((state) => state.join() === on.join())).toBe(true);
  // The names that systemd-escape gives.
  expect(seen.links).toEqual(expect.arrayContaining(seen.expected));
  expect(seen.links).toHaveLength(2 + 48);
  expect(new Set(seen.when)).toEqual(new Set(many));
  expect(Object.keys(seen.own)).toHaveLength(1 + 48);
  await review(page, "pool=many", ["*-*-09 04:00", many[1]]);
  started = Date.now();
  await apply(page);
  const changed = Date.now() - started;
  await review(page, "pool=many", never);
  started = Date.now();
  await apply(page);
  const disabled = Date.now() - started;
  console.log(
    `24 disks: on in ${enabled} ms, other times in ${changed} ms, off in ${disabled} ms`,
  );
  expect(Math.max(enabled, changed, disabled)).toBeLessThan(20_000);
  seen = step("look").cli;
  expect([seen.on, seen.links.length]).toEqual([[on, on], 2]);
  expect([seen.when[1], Object.keys(seen.own).length]).toEqual([long, 1]);

  // The next date passes without Zino, at the time of its file.
  seen = step("without-zino").cli;
  expect([seen.on, seen.failed]).toEqual([[on, on], []]);
  expect(seen.tests[0]).toBe("Extended offline");

  // The other grants change no schedule.
  await signIn(page);
  await page.goto(`${form}?pool=drives`);
  await expect(main(page)).toContainText("needs `--schedules`");
});
