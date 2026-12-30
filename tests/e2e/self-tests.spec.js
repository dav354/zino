// Disks that test themselves by timers of Zino, on a real systemd.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const button = (page, name) => page.getByRole("button", { name });
const heading = (page) => page.locator("h1");
const main = (page) => page.locator("main");
const form = "/schedules/self-tests";
const sata = "ata-QEMU_HARDDISK_zino-ata";
const on = ["active", "enabled"];
// Those of the unit files need no other file.
const usual = {
  short: "Mon *-*-01..14,18..31 00:00:00",
  long: "*-*-15 00:00:00",
};
const dates = Object.values(usual);
const idle = (state) => !state.includes("active") && !state.includes("enabled");

async function review(page, whose, work, when) {
  await page.goto(`${form}?${whose}&work=${work}`);
  // The form for a disk that is gone only offers "off".
  if (whose.startsWith("pool=")) {
    await page.getByLabel("When").fill(when);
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

async function apply(page, result = "Done") {
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText(
    new RegExp(`^${result}: change (short|long) self-test$`),
  );
}

async function set(page, whose, work, when) {
  await review(page, whose, work, when);
  await apply(page);
}

// The helper dies while one of its commands waits.
async function killed(page, hold) {
  step(hold);
  const applied = button(page, "Apply").click();
  await page.waitForTimeout(1000);
  const seen = step("kill").cli;
  await applied;
  await expect(heading(page)).toHaveText(/^Not done: change/);
  return seen;
}

test.use({ actionTimeout: 60_000 });

test("disks test themselves by what the page says", async ({ browser }) => {
  test.setTimeout(600_000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);

  // Killed between the files, daemon-reload and enable: the same choice goes on.
  const drives = "pool=drives";
  await review(page, drives, "long", "Sat 03:00");
  await expect(main(page)).toContainText(
    "cannot test themselves: nvme-QEMU_NVMe_Ctrl_zino-nvme",
  );
  let seen = await killed(page, "hold-reload");
  expect([seen.files.length, seen.links]).toEqual([2, []]);
  expect(Object.values(seen.own)).toEqual([
    expect.stringContaining(text("Sat *-*-* 03:00:00")),
  ]);
  await page.goto(`${form}?${drives}&work=long`);
  await expect(main(page)).toContainText("No timer uses the unit files");
  await expect(main(page)).toContainText("off, but a time is left");
  await review(page, drives, "long", usual.long);
  seen = await killed(page, "hold-enable");
  expect([seen.files.length, seen.links]).toEqual([2, []]);
  await set(page, drives, "long", usual.long);
  seen = step("look").cli;
  expect([idle(seen.on[0]), seen.on[1], seen.files.length]).toEqual([
    true,
    on,
    2,
  ]);
  await set(page, drives, "short", usual.short);
  seen = step("look").cli;
  expect([seen.on, seen.files.length, seen.failed]).toEqual([[on, on], 4, []]);
  expect(Object.keys(seen.next).sort()).toEqual(seen.links);
  expect([seen.when, seen.own]).toEqual([dates, {}]);

  const checked = step("verify").cli;
  console.log(checked.security);
  expect([checked.verify, checked.result]).toEqual([[], "success"]);
  expect(checked.tests).toEqual(["Short offline"]);

  await page.goto("/schedules");
  const row = (work) =>
    page.locator(`[data-schedule="zino-selftest-${work}@*.timer"]`);
  for (const work of ["short", "long"]) {
    await expect(row(work)).toContainText("on 1 of 2 disks");
    await expect(row(work)).toContainText(
      "the page of each disk shows its tests",
    );
  }

  // The disk is gone: the timers stay, a run fails, and "off" leaves nothing red.
  const gone = `disk=${sata}`;
  seen = step("pull").cli;
  expect([seen.on, seen.failed.length]).toEqual([[on, on], 1]);
  await shows(page, row("short"), "Disk missing", "failed");
  await expect(row("long")).toContainText("Disk missing");
  await review(page, gone, "short");
  seen = await killed(page, "hold-reset");
  expect([idle(seen.on[0]), seen.on[1]]).toEqual([true, on]);
  expect([seen.files.length, seen.failed.length]).toEqual([4, 1]);
  await shows(page, row("short"), "failed");
  await review(page, gone, "short");
  await apply(page);
  seen = step("look").cli;
  expect([seen.files.length, seen.links.length, seen.failed]).toEqual([
    2,
    1,
    [],
  ]);
  await review(page, gone, "long");
  await apply(page);
  seen = step("look").cli;
  expect([seen.files, seen.links, seen.failed]).toEqual([[], [], []]);
  await page.goto("/schedules");
  await expect(row("short").or(row("long"))).toHaveCount(0);

  step("plug");
  await set(page, drives, "short", usual.short);
  await set(page, drives, "long", usual.long);
  expect(step("look").cli.on).toEqual([on, on]);

  // The other test does not need a file that someone changed.
  step("by-hand");
  await review(page, drives, "long", "Sat 03:00");
  await expect(page.getByRole("alert")).toContainText("by hand");
  await review(page, drives, "short", "Sat 03:00");
  await expect(button(page, "Apply")).toBeVisible();
  step("by-hand-gone");

  // Root and the page take only what systemd takes.
  for (const [time, why] of [
    ["0 3 * * 6", "cron"],
    ["soon", "systemd does not understand"],
    ["*-02-30 03:00", "never comes"],
  ]) {
    await review(page, drives, "long", time);
    await expect(page.getByRole("alert")).toContainText(why);
  }

  // Timers that are on get another time, also after a helper that was killed before systemd
  // read the file.
  const long = "*-*-20 05:00:00";
  await review(page, drives, "short", "Sat 03:00");
  await expect(main(page)).toContainText(
    `the long test has the time ${usual.long}, so a short test can begin while a long one runs`,
  );
  seen = await killed(page, "hold-reload");
  expect([seen.on, seen.when]).toEqual([[on, on], dates]);
  expect(Object.keys(seen.own)).toHaveLength(1);
  await set(page, drives, "short", usual.short);
  await set(page, drives, "long", "*-*-20 05:00");
  seen = step("look").cli;
  expect([seen.on, seen.when]).toEqual([
    [on, on],
    [usual.short, long],
  ]);
  expect(Object.values(seen.own)).toEqual([
    expect.stringContaining(text(long)),
  ]);

  // A file changed by hand stays.
  seen = step("time-by-hand").cli;
  await review(page, drives, "long", usual.long);
  await expect(page.getByRole("alert")).toContainText("changed by hand");
  expect(step("look").cli.own).toEqual(seen.own);
  step("time-by-hand-gone");

  // Many disks with every character that a name may have.
  const many = "pool=many";
  expect(step("many").cli.links).toHaveLength(2);
  await review(page, many, "long", usual.long);
  step("mask");
  // The review is outdated by now, and the next one cannot be carried out.
  await button(page, "Apply").click();
  await expect(page.getByRole("alert")).toBeVisible();
  await apply(page, "Not done");
  expect(step("look-many").cli.links).toHaveLength(2);
  step("unmask");
  step("refuse");
  await review(page, many, "long", usual.long);
  await apply(page, "Not done");
  expect(step("look-many").cli.links).toHaveLength(2 + 23);
  step("refuse-gone");
  await set(page, many, "long", "off");

  // Another pool has other times, and each timer needs a file for that.
  const took = {};
  const timed = async (what, work, when) => {
    await review(page, many, work, when);
    const started = Date.now();
    await apply(page);
    took[what] = Date.now() - started;
  };
  await timed("short on", "short", "*-*-08 04:00:00");
  await timed("long on", "long", "*-*-22 04:00:00");
  seen = step("look-many").cli;
  expect(seen.on.every((state) => state.join() === on.join())).toBe(true);
  // The names that systemd-escape gives.
  expect(seen.links).toEqual(expect.arrayContaining(seen.expected));
  expect(seen.links).toHaveLength(2 + 48);
  expect(new Set(seen.when)).toEqual(
    new Set(["*-*-08 04:00:00", "*-*-22 04:00:00"]),
  );
  expect(Object.keys(seen.own)).toHaveLength(1 + 48);
  await timed("another time", "long", "*-*-23 04:00:00");
  await timed("long off", "long", "off");
  seen = step("look-many").cli;
  expect([seen.links.length, Object.keys(seen.own).length]).toEqual([
    2 + 24,
    1 + 24,
  ]);
  await timed("short off", "short", "off");
  console.log(`24 disks, in ms: ${JSON.stringify(took)}`);
  expect(Math.max(...Object.values(took))).toBeLessThan(20_000);
  seen = step("look").cli;
  expect([seen.on, seen.links.length]).toEqual([[on, on], 2]);
  expect([seen.when[1], Object.keys(seen.own).length]).toEqual([long, 1]);

  // The next date passes without Zino, at the time of its file.
  seen = step("without-zino").cli;
  expect([seen.on, seen.failed]).toEqual([[on, on], []]);
  expect(seen.tests[0]).toBe("Extended offline");

  // The other grants change no schedule.
  await signIn(page);
  await page.goto(`${form}?${drives}&work=long`);
  await expect(main(page)).toContainText("needs `--schedules`");
});
