// Policies for snapshots, carried out by the packaged sanoid on a real systemd.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const dataset = "tank/media";
const covered = [dataset, `${dataset}/photos`, `${dataset}/with space`];
const on = ["enabled", "active"];
const old = (name) => `${dataset}@${name}`;
// Of a person and of other programs.
const foreign = [
  "before-upgrade",
  "backup_daily",
  "zfs-auto-snap_daily-2020-01-01-0000",
].map(old);
const button = (page, name) => page.getByRole("button", { name });
const heading = (page) => page.locator("h1");
const main = (page) => page.locator("main");
const row = (page) => page.locator('[data-schedule="zino-snapshots.timer"]');

async function review(page, keep, name = dataset) {
  await page.goto(`/schedules/snapshots?dataset=${name}`);
  if (keep === "off") {
    await page.getByLabel("Keep").fill("off");
  } else {
    await page.getByLabel("Keep").fill(keep);
    await page.getByLabel("With everything below").check();
  }
  await button(page, "Review").click();
  await expect(button(page, "Apply")).toBeVisible();
}

const confirm = (page) => page.getByLabel(/Type .* to confirm/).fill(dataset);

async function apply(page, result = "Done", name = dataset) {
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText(
    `${result}: change snapshot schedule of ${name}`,
  );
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

// Pages share a reading for a moment, so a change outside of Zino shows a little later.
async function shows(page, ...texts) {
  await expect(async () => {
    await page.goto("/schedules");
    for (const text of texts) {
      await expect(row(page)).toContainText(text, { timeout: 1000 });
    }
  }).toPass({ timeout: 30_000 });
}

// The snapshots that sanoid took, by dataset and kind. Each name holds the time in UTC.
function taken(seen) {
  const found = {};
  for (const [name, created] of Object.entries(seen.snapshots)) {
    const parts =
      /^(.*)@autosnap_(\d{4}-\d\d-\d\d)_(\d\d:\d\d:\d\d)_([a-z]+)$/.exec(name);
    if (!parts) continue;
    const named = Date.parse(`${parts[2]}T${parts[3]}Z`) / 1000;
    expect(Math.abs(named - created)).toBeLessThan(120);
    const key = `${parts[1]} ${parts[4]}`;
    found[key] = (found[key] ?? 0) + 1;
  }
  return found;
}

const each = (datasets, counts) =>
  Object.fromEntries(
    datasets.flatMap((name) =>
      Object.entries(counts).map(([kind, count]) => [`${name} ${kind}`, count]),
    ),
  );

test.use({ actionTimeout: 60_000 });

test("sanoid keeps what the page says", async ({ browser }) => {
  test.setTimeout(600_000);
  const visit = async () => {
    const page = await browser.newPage({ javaScriptEnabled: false });
    await signIn(page);
    return page;
  };
  let page = await visit();

  // The review names what the first run deletes, and what keeps the rest.
  await review(page, "24h 1d");
  const said = main(page);
  await expect(said).toContainText(
    `Deleted at the next run: ${old("autosnap_plain_daily")}`,
  );
  await expect(said).toContainText(
    `Too old, but stays because of a hold: ${old("autosnap_held_daily")}`,
  );
  await expect(said).toContainText(
    `Too old, but stays for its clone tank/clone: ${old("autosnap_cloned_daily")}`,
  );
  await expect(said).toContainText(
    `Falls under the policy: ${old("autosnap_young_daily")}`,
  );
  for (const name of foreign) {
    await expect(said).not.toContainText(name);
  }

  // sanoid does not take the file: nothing stays behind.
  await confirm(page);
  step("break-defaults");
  await apply(page, "Not done");
  let seen = step("look").cli;
  expect([seen.files, seen.directory]).toEqual([[], false]);
  step("mend-defaults");

  // Killed between the files, daemon-reload and enable: the same choice goes on.
  for (const hold of ["hold-reload", "hold-enable"]) {
    await review(page, "24h 1d");
    await confirm(page);
    seen = await killed(page, hold);
    expect(seen.files).toHaveLength(3);
    expect(seen.on).not.toContain("active");
  }
  await review(page, "24h 1d");
  await confirm(page);
  await apply(page);
  seen = step("look").cli;
  expect([seen.on, seen.files.length, taken(seen)]).toEqual([on, 3, {}]);
  const checked = step("verify").cli;
  expect(checked.verify).toEqual([]);
  console.log(
    `sanoid --readonly as zino: ${JSON.stringify(checked.unprivileged)}`,
  );
  await shows(page, "keeps 24 hourly and 1 daily", "not run yet");

  // Exactly what the review said.
  seen = step("take").cli;
  console.log(seen.journal.join("\n"));
  expect(seen.result).toBe("success");
  expect(taken(seen)).toEqual(each(covered, { hourly: 1, daily: 1 }));
  const left = Object.keys(seen.snapshots);
  expect(left).toEqual(
    expect.arrayContaining([
      ...foreign,
      ...["held", "cloned", "young"].map((name) =>
        old(`autosnap_${name}_daily`),
      ),
    ]),
  );
  expect(left).not.toContain(old("autosnap_plain_daily"));
  await shows(page, "OK");

  // The next hour, a new dataset and no Zino.
  seen = step("without-zino").cli;
  expect(taken(seen)).toEqual({
    ...each(covered, { hourly: 2, daily: 1 }),
    [`${dataset}/later hourly`]: 1,
  });
  expect(Object.keys(seen.snapshots)).not.toContain(
    old("autosnap_young_daily"),
  );
  await page.close();
  page = await visit();
  await shows(page, "OK");

  // sanoid ends well although no snapshot worked.
  seen = step("fail-silently").cli;
  expect([seen.result, seen.failed]).toEqual(["success", []]);
  expect(taken(seen)[`${dataset} hourly`]).toBe(2);
  await page.close();
  page = await visit();
  await shows(page, "failed", "a snapshot that was due is missing");
  seen = step("mend").cli;
  expect(taken(seen)[`${dataset} hourly`]).toBe(3);
  await shows(page, "OK");

  // A lower count needs the name. The timer goes on.
  await review(page, "12h 1d");
  await expect(main(page)).toContainText("Keeps fewer than before: hourly.");
  await confirm(page);
  await apply(page);
  seen = step("look").cli;
  expect([seen.on, seen.config.includes("hourly = 12")]).toEqual([on, true]);
  await review(page, "24h 1d");
  await apply(page);

  // A file changed by hand stays, and shows as that.
  step("by-hand");
  await page.goto(`/schedules/snapshots?dataset=${dataset}`);
  await expect(main(page)).toContainText("changed by hand");
  seen = step("look").cli;
  expect(seen.config).toContain("frequently = 4");
  await page.goto("/schedules");
  await expect(
    page.locator('[data-schedule="/etc/sanoid/zino/sanoid.conf"]'),
  ).toContainText("External");
  step("by-hand-gone");

  // The end deletes no snapshot, also if the helper dies on the way.
  const before = step("look").cli.snapshots;
  await expect(async () => {
    await review(page, "off");
  }).toPass({ timeout: 30_000 });
  await expect(main(page)).toContainText("nothing deletes them any more");
  seen = await killed(page, "hold-disable");
  expect([seen.on, seen.files.length]).toEqual([on, 3]);
  await review(page, "off");
  await apply(page);
  seen = step("look").cli;
  expect([seen.files, seen.directory, seen.failed]).toEqual([[], false, []]);
  expect(seen.on).not.toContain("active");
  expect(seen.snapshots).toEqual(before);
  await page.goto("/schedules");
  await expect(row(page)).toHaveCount(0);

  // A policy counts by name: a renamed dataset loses it, and another one gets it.
  const photos = `${dataset}/photos`;
  await review(page, "24h 2d", photos);
  await apply(page, "Done", photos);
  const hourly = (seen, name) => taken(seen)[`${name} hourly`] ?? 0;
  const had = hourly(step("look").cli, photos);
  seen = step("rename").cli;
  expect([seen.result, seen.failed]).toEqual(["success", []]);
  expect(hourly(seen, `${dataset}/moved`)).toBe(had);
  await shows(page, "Dataset missing");
  seen = step("another").cli;
  expect(hourly(seen, photos)).toBe(1);
  expect(hourly(seen, `${dataset}/moved`)).toBe(had);
  await shows(page, "other dataset");
  await review(page, "off", photos);
  await apply(page, "Done", photos);
  expect(step("look").cli.files).toEqual([]);
});
