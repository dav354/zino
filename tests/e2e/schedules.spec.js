// When a pool is scrubbed: by Debian's cron job or by a timer of OpenZFS, on a real systemd.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const button = (page, name) => page.getByRole("button", { name });
const heading = (page) => page.locator("h1");
const main = (page) => page.locator("main");
const on = ["enabled", "active"];
const off = ["disabled", "inactive"];
const form = "/schedules/timer?pool=tank&work=scrub";
const day = (seconds) => new Date(seconds * 1000).getUTCDate();

const file = (time) =>
  `# Written by Zino. It does not touch this file after a change by hand.\n[Timer]\nOnCalendar=\nOnCalendar=${time}\n`;

async function review(page, when, at = form) {
  await page.goto(at);
  await page.getByLabel("When").fill(when);
  await button(page, "Review").click();
}

async function apply(page, result = "Done: change scrub schedule") {
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText(result);
}

test.use({ actionTimeout: 40_000 });

test("a pool is always scrubbed by what the page says", async ({ browser }) => {
  test.setTimeout(600_000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  const commands = page.locator("[data-command]");
  await page.goto(form);
  await expect(page.getByLabel("When")).toHaveValue("cron");

  // From cron to a timer that was never on: nothing runs before the next date.
  await review(page, "monthly");
  await expect(main(page)).toContainText("It first runs on the next date.");
  await expect(main(page)).toContainText("The property goes with the pool");
  await apply(page);
  let seen = step("look").cli;
  expect([seen.monthly.on, seen.weekly.on, seen.property]).toEqual([
    on,
    off,
    "disable",
  ]);
  // Up to an hour late, and perhaps the first is today.
  expect(day(seen.monthly.next)).toBe(1);
  expect(seen.scrub).toBe("inactive");

  // Off, and on again long after: the review says that it runs at once.
  await review(page, "off");
  await expect(main(page)).toContainText("nothing scrubs this pool after that");
  await apply(page);
  expect(step("look").cli.monthly.on).toEqual(off);
  step("old-stamp");
  await review(page, "monthly");
  await expect(main(page)).toContainText("starts within an hour");
  await apply(page);
  seen = step("look").cli;
  const started = seen.scanning || seen.scrub !== "inactive";
  expect(started || seen.monthly.next - seen.now < 3600 + 60).toBe(true);

  // Back to cron, then killed between the timer and the property.
  await review(page, "cron");
  await apply(page);
  seen = step("look").cli;
  expect([seen.monthly.on, seen.property]).toEqual([off, "-"]);
  await review(page, "weekly");
  step("hold");
  const applied = button(page, "Apply").click();
  await page.waitForTimeout(1000);
  seen = step("kill").cli;
  await applied;
  await expect(heading(page)).toHaveText("Not done: change scrub schedule");
  expect([seen.weekly.on, seen.property]).toEqual([on, "-"]);
  await page.goto(form);
  await expect(main(page)).toContainText("More than one schedule is on");
  await review(page, "weekly");
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs set -- org.debian:periodic-scrub=disable tank",
  );
  await apply(page);
  seen = step("look").cli;
  expect([seen.weekly.on, seen.property]).toEqual([on, "disable"]);

  // Off holds when a stopped cron comes back.
  await review(page, "cron");
  await apply(page);
  step("cron-stop");
  await page.goto(form);
  await expect(main(page)).toContainText("Cron does not run now.");
  await review(page, "off");
  await apply(page);
  seen = step("cron-start").cli;
  expect([seen.weekly.on, seen.monthly.on, seen.property]).toEqual([
    off,
    off,
    "disable",
  ]);
  await page.goto(form);
  // Nothing scrubs the pool, so the form suggests a time.
  await expect(page.getByLabel("When")).toHaveValue("*-*-01 02:30");

  // A date of the operator counts, and its change after the review stops the plan.
  step("drop-in");
  await page.goto(form);
  await expect(main(page)).toContainText(
    "The monthly timer runs at *-*-15 04:00:00. /etc/systemd/system/zfs-scrub-monthly@.timer.d/later.conf changes it.",
  );
  await review(page, "*-*-15 04:00");
  await expect(commands).toHaveText(
    "/usr/bin/systemctl enable --now -- zfs-scrub-monthly@tank.timer",
  );
  step("drop-in-gone");
  await button(page, "Apply").click();
  await expect(main(page)).toContainText("changed after the preview");
  expect(step("look").cli.monthly.on).toEqual(off);
  step("drop-in");
  await review(page, "*-*-15 04:00");
  await apply(page);
  seen = step("look").cli;
  expect([seen.monthly.on, seen.time]).toEqual([on, null]);

  step("mask");
  await review(page, "Sun 03:00");
  await expect(page.getByRole("alert")).toContainText("has masked this timer");
  step("unmask");
  expect(step("look").cli.monthly.on).toEqual(on);

  // The unit of a paused or cancelled scrub ends well, but the page does not call it OK.
  const row = page.locator('[data-schedule="zfs-scrub-monthly@tank.timer"]');
  const shows = (state) =>
    expect(async () => {
      await page.goto("/schedules");
      await expect(row).toContainText(state, { timeout: 1000 });
    }).toPass({ timeout: 30_000 });
  const ends = (name) => {
    const { unit, scan } = step(name).cli;
    expect(unit, scan).toEqual(["inactive", "success"]);
  };
  step("scrub");
  await shows("running");
  ends("scrub-pause");
  await shows("paused");
  ends("scrub-cancel");
  await shows("cancelled");

  // A scrub that runs goes on without its timer.
  expect(step("scrub").cli.scanning).toBe(true);
  await review(page, "off");
  await apply(page);
  seen = step("look").cli;
  expect([seen.scanning, seen.monthly.on]).toEqual([true, off]);
  ends("scrub-cancel");
  step("drop-in-gone");

  // A time of its own, given to a timer that is off, then to one that is on.
  step("new-stamp");
  await review(page, "Sat 03:00");
  await expect(main(page).locator("[data-dates] li")).toHaveCount(3);
  await expect(main(page).locator("[data-dates] code")).toHaveText(
    "Sat *-*-* 03:00:00",
  );
  await apply(page);
  seen = step("look").cli;
  expect([seen.monthly.on, seen.time]).toEqual([
    on,
    file("Sat *-*-* 03:00:00"),
  ]);
  let next = new Date(seen.monthly.next * 1000);
  expect([next.getUTCDay(), next.getUTCHours()]).toEqual([6, 3]);
  await review(page, "Sun *-*-08..14 00:24");
  await expect(commands).toHaveText("/usr/bin/systemctl daemon-reload");
  await apply(page);
  seen = step("look").cli;
  expect(seen.time).toBe(file("Sun *-*-08..14 00:24:00"));
  next = new Date(seen.monthly.next * 1000);
  expect(next.getUTCDay()).toBe(0);
  expect(Math.ceil(next.getUTCDate() / 7)).toBe(2);

  // Back to the packaged date, and off, without a file.
  await review(page, "monthly");
  await apply(page);
  seen = step("look").cli;
  expect([seen.monthly.on, seen.time]).toEqual([on, null]);
  expect(day(seen.monthly.next)).toBe(1);
  await review(page, "Sat 03:00");
  await apply(page);
  await review(page, "off");
  await apply(page);
  seen = step("look").cli;
  expect([seen.monthly.on, seen.time]).toEqual([off, null]);

  // Refused before anything is planned.
  for (const [text, why] of [
    ["0 3 * * 6", "looks like a line for cron"],
    ["someday", "systemd does not understand this time"],
    ["*-02-30", "This time never comes."],
  ]) {
    await review(page, text);
    await expect(page.getByRole("alert")).toContainText(why);
  }

  // Killed after the file was written, before systemd read it.
  await review(page, "Sat 03:00");
  step("hold-reload");
  const cut = button(page, "Apply").click();
  await page.waitForTimeout(1000);
  seen = step("kill").cli;
  await cut;
  await expect(heading(page)).toHaveText("Not done: change scrub schedule");
  expect([seen.monthly.on, seen.time]).toEqual([
    off,
    file("Sat *-*-* 03:00:00"),
  ]);
  await review(page, "Sat 03:00");
  await apply(page);
  expect(step("look").cli.monthly.on).toEqual(on);

  // A file changed by hand is shown and stays.
  step("by-hand");
  await page.goto(form);
  await expect(main(page)).toContainText("zino.conf was changed by hand");
  await review(page, "Sun 03:00");
  await expect(page.getByRole("alert")).toContainText("was changed by hand");
  await review(page, "off");
  await apply(page);
  seen = step("look").cli;
  expect(seen.monthly.on).toEqual(off);
  expect(seen.time).toContain("Persistent=false");
  expect(step("by-hand-gone").cli.time).toBeNull();

  // TRIM has timers, a file and a property of its own.
  const trim = "/schedules/timer?pool=tank&work=trim";
  for (const [when, state, property, time] of [
    ["Sat 05:00", on, "disable", file("Sat *-*-* 05:00:00")],
    ["cron", off, "enable", null],
    ["off", off, "disable", null],
  ]) {
    await review(page, when, trim);
    await apply(page, "Done: change TRIM schedule");
    seen = step("look").cli.trim;
    expect([seen.on, seen.property, seen.time]).toEqual([
      state,
      property,
      time,
    ]);
  }

  // Without Zino the timer runs at its date.
  await review(page, "*:00");
  await expect(main(page)).toContainText("less than two days apart");
  await apply(page);
  seen = step("without-zino").cli;
  expect([seen.monthly.on, seen.time, seen.ran]).toEqual([
    on,
    file("*-*-* *:00:00"),
    true,
  ]);

  // The other grants change no schedule.
  await signIn(page);
  await page.goto(form);
  await expect(main(page)).toContainText("needs `--schedules`");
});
