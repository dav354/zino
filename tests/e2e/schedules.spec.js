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

async function review(page, when) {
  await page.goto(form);
  await page.getByLabel("When").selectOption(when);
  await button(page, "Review").click();
}

async function apply(page, result = "Done: change scrub schedule") {
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText(result);
}

test.use({ actionTimeout: 40_000 });

test("a pool is always scrubbed by what the page says", async ({ browser }) => {
  test.setTimeout(400_000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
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
  await expect(page.getByLabel("When")).toHaveValue("off");

  // A date of the operator counts, and its change after the review stops the plan.
  step("drop-in");
  await page.goto(form);
  await expect(page.getByLabel("When")).toContainText("*-*-15 04:00:00");
  await review(page, "monthly");
  await expect(main(page)).toContainText(
    "*-*-15 04:00:00, as /etc/systemd/system/zfs-scrub-monthly@.timer.d/later.conf sets it",
  );
  step("drop-in-gone");
  await button(page, "Apply").click();
  await expect(main(page)).toContainText("changed after the preview");
  expect(step("look").cli.monthly.on).toEqual(off);
  step("drop-in");
  await review(page, "monthly");
  await apply(page);
  seen = step("look").cli;
  expect(seen.monthly.on).toEqual(on);

  step("mask");
  await review(page, "weekly");
  await expect(page.getByRole("alert")).toContainText("has masked this timer");
  expect(step("look").cli.monthly.on).toEqual(on);
  step("unmask");

  // A scrub that runs goes on without its timer.
  expect(step("scrub").cli.scanning).toBe(true);
  await review(page, "off");
  await apply(page);
  seen = step("look").cli;
  expect([seen.scanning, seen.monthly.on]).toEqual([true, off]);
  await review(page, "monthly");
  await apply(page);
  expect(step("without-zino").cli.monthly.on).toEqual(on);

  // The other grants change no schedule.
  await signIn(page);
  await page.goto(form);
  await expect(main(page)).toContainText("needs `--schedules`");
});
