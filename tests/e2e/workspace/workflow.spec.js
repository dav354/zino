// Navigation, dialogs and changes, on the invented NAS.
const { test, expect } = require("@playwright/test");
const barriers = require("../axe");

const treeLink = (page, path) => page.locator(`#tree a[href="${path}"]`);
const toggle = (page) => page.locator("#panel-toggle");
const photosPath = "/datasets/demo-media/photos";

test("tree and tabs lead to devices, properties and snapshots", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("link", { name: "demo-backup" }).first().click();
  await expect(page).toHaveURL(/\/pools\/demo-backup$/);
  await expect(page.locator('tr[data-vdev="sdf"]')).toContainText("FAULTED");
  await treeLink(page, photosPath).click();
  await expect(page).toHaveURL(/\/datasets\/demo-media\/photos$/);
  await expect(
    page.locator('tr[data-property="compression"] [data-field="source"]'),
  ).toHaveText("Inherited from demo-media");
  await page.getByRole("link", { name: "Snapshots" }).click();
  const snapshots = page.locator('table[data-section="snapshots"]');
  await expect(snapshots.locator("tbody a")).toHaveText([
    "@daily",
    "@weekly-2026-50",
    "@monthly-2026-11",
  ]);
  await expect(snapshots.locator("time").first()).toHaveText(
    /^18 Dec( 2026)? \d\d:\d\d$/,
  );
});

test("the first stop of the keyboard leads past the tree", async ({ page }) => {
  await page.goto(photosPath);
  await page.keyboard.press("Tab");
  const skip = page.getByRole("link", { name: "Skip to content" });
  await expect(skip).toBeFocused();
  await expect(skip).toBeInViewport({ ratio: 1 });
  await page.keyboard.press("Enter");
  await expect(page.locator("#main")).toBeFocused();
  // Hidden by clipping, which Firefox does not count as outside of the viewport.
  await expect(skip).toHaveCSS("clip-path", "inset(50%)");
  await page.keyboard.press("Tab");
  await expect(
    page.locator("main").getByRole("link", { name: "Pool demo-media" }),
  ).toBeFocused();
  // The tree still swaps the page, and Back returns to it.
  await treeLink(page, "/datasets/demo-media/library").click();
  await expect(page.locator("main h1")).toHaveText("demo-media/library");
  await page.goBack();
  await expect(page.locator("main h1")).toHaveText("demo-media/photos");
});

test("the second stop leads to the pages of the host", async ({ page }) => {
  await page.goto(photosPath);
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  const skip = page.getByRole("link", { name: "Skip to the end of the tree" });
  await expect(skip).toBeFocused();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Tab");
  await expect(
    page.locator("#host-pages a, #host-pages summary").first(),
  ).toBeFocused();
});

test("Escape closes a menu, and the focus stays where the work was", async ({
  page,
}) => {
  await page.goto(photosPath);
  const more = page.locator("#more-actions > summary");
  const destroy = page.getByRole("button", { name: "Destroy" });
  await more.press("Enter");
  await expect(destroy).toBeVisible();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Escape");
  await expect(destroy).toBeHidden();
  await expect(more).toBeFocused();
  // The entry is gone with its menu when the dialog closes.
  await more.press("Enter");
  await destroy.click();
  const dialog = page.getByRole("dialog", { name: /^Review: / });
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(destroy).toBeHidden();
  await expect(more).toBeFocused();
});

test("the selected dataset stays above the foot of the tree", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 540 });
  await page.goto("/datasets/demo-media/vm");
  const bottom = async (part) => {
    const box = await page.locator(part).boundingBox();
    return box.y + box.height;
  };
  const foot = await page.locator("#host-pages").boundingBox();
  await expect
    .poll(() => bottom('#tree a[aria-current="page"]'))
    .toBeLessThanOrEqual(foot.y + 1);
});

function watch(page) {
  const problems = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  page.on("console", (message) => {
    if (/Content Security Policy/.test(message.text()))
      problems.push(message.text());
  });
  return problems;
}

test("tabs and tree change the URL while tree and tasks keep their state", async ({
  page,
}) => {
  const problems = watch(page);
  let streams = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/events")) streams++;
  });
  await page.goto(photosPath);
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  await toggle(page).click();
  const homes = page.locator('[data-branch="demo-media/homes"] summary');
  await homes.click();
  const alex = treeLink(page, "/datasets/demo-media/homes/alex");
  await expect(alex).toBeHidden();
  await page.getByRole("link", { name: "Snapshots" }).click();
  await expect(page).toHaveURL(`${photosPath}?tab=snapshots`);
  await treeLink(page, "/datasets/demo-media/library").click();
  await expect(page).toHaveURL("/datasets/demo-media/library");
  await expect(page.locator("main h1")).toHaveText("demo-media/library");
  await expect(page).toHaveTitle(/^demo-media\/library /);
  await expect(treeLink(page, "/datasets/demo-media/library")).toBeFocused();
  await expect(alex).toBeHidden();
  await page.goBack();
  await expect(page).toHaveURL(`${photosPath}?tab=snapshots`);
  await expect(page.locator("main h1")).toHaveText("demo-media/photos");
  await expect(page.locator('.tabs [aria-current="page"]')).toContainText(
    "Snapshots",
  );
  await expect(page.locator('#tree [aria-current="page"]')).toHaveAttribute(
    "href",
    photosPath,
  );
  await expect(alex).toBeHidden();
  await expect(page.locator("#panel-body")).toBeHidden();
  expect(streams).toBe(1);
  // A child reached from its parent's page opens the closed branch.
  await page.goto("/datasets/demo-media/homes");
  await page.locator("main").getByRole("link", { name: "alex" }).click();
  await expect(alex).toBeVisible();
  await expect(alex).toHaveAttribute("aria-current", "page");
  expect(problems).toEqual([]);
});

test("a dataset is created with its permissions and shares", async ({ page }, {
  repeatEachIndex,
}) => {
  const child = `drop-${repeatEachIndex}`;
  const problems = watch(page);
  await page.goto("/datasets/demo-media/exchange");
  await page.getByRole("link", { name: "Create dataset" }).click();
  const dialog = page.getByRole("dialog");
  const field = (name) => dialog.locator(`[name="${name}"]`);
  const button = (name) => dialog.getByRole("button", { name });
  await field("name").fill(child);
  await expect(field("owner")).toBeHidden();
  await dialog.getByText("Permissions and shares").click();
  await field("user:1000").selectOption("write");
  await field("access:alex").selectOption("write");
  await field("write").fill("10.20.0.15");
  await button("Preview creation").click();
  const command = dialog.locator("[data-command]");
  await expect(command).toContainText("setfacl --set u::rwx,u:1000:rwx,");
  await expect(command).toContainText("exportfs -ra");
  await expect(dialog.locator("[data-difference]")).toHaveCount(2);
  await button("Back to the form").click();
  await expect(field("user:1000")).toHaveValue("write");
  await expect(field("write")).toHaveValue("10.20.0.15");
  await button("Preview creation").click();
  await button("Apply").click();
  await expect(dialog.locator("h1")).toHaveText(
    `Done: create filesystem demo-media/exchange/${child}`,
  );
  await page.goto("/shares");
  const rows = page.locator("main tr").filter({ hasText: `/${child}` });
  await expect(rows).toHaveCount(2);
  for (const row of await rows.all()) await expect(row).toContainText("Zino");
  // Other tests count the shares.
  const remove = (name) => page.getByRole("button", { name, exact: true });
  await remove(`Remove SMB share ${child}`).click();
  await dialog.getByRole("link", { name: "Close" }).click();
  await remove(`Remove NFS share /srv/media/exchange/${child}`).click();
  await button("Review changes").click();
  await button("Apply").click();
  await expect(dialog.locator("h1")).toHaveText("Done: change shares");
  expect(problems).toEqual([]);
});

test("a dataset is created in one dialog that returns to its button", async ({
  page,
}, { repeatEachIndex }) => {
  const child = `inbox-${repeatEachIndex}`;
  const problems = watch(page);
  await page.goto("/datasets/demo-media/exchange");
  const opener = page.getByRole("link", { name: "Create dataset" });
  await opener.press("Enter");
  const dialog = page.getByRole("dialog");
  const name = dialog.locator('[name="name"]');
  await expect(name).toBeFocused();
  await name.fill(child);
  await dialog.getByRole("button", { name: "Media" }).click();
  await expect(dialog.locator('[name="recordsize"]')).toHaveValue("1M");
  await expect(name).toHaveValue(child);
  await name.press("Enter");
  await expect(dialog.locator("[data-command]")).toHaveText(
    `/usr/sbin/zfs create -o atime=off -o recordsize=1048576 -- demo-media/exchange/${child}`,
  );
  await expect(dialog.locator("h1")).toBeFocused();
  await dialog.getByRole("button", { name: "Back to the form" }).click();
  await expect(name).toHaveValue(child);
  await name.fill("bad/name");
  await dialog.getByRole("button", { name: "Preview creation" }).click();
  await expect(dialog.getByRole("alert")).toContainText("without a slash");
  await expect(name).toHaveValue("bad/name");
  await name.fill(child);
  await dialog.getByRole("button", { name: "Preview creation" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    `Done: create filesystem demo-media/exchange/${child}`,
  );
  await expect(dialog).toContainText("read the result back");
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(
    treeLink(page, `/datasets/demo-media/exchange/${child}`),
  ).toBeVisible();
  await expect(opener).toBeFocused();
  await expect(page).toHaveURL("/datasets/demo-media/exchange");
  // Escape leaves without a change and removes the entered values.
  await opener.click();
  await dialog.locator('[name="name"]').fill("dropped");
  await page.keyboard.press("Escape");
  await expect(opener).toBeFocused();
  await expect(page.locator("#dialog-body")).toBeEmpty();
  expect(problems).toEqual([]);
});

test("a dialog explains an ended session and a lost connection", async ({
  page,
}) => {
  await page.goto("/datasets/demo-media/exchange");
  const dialog = page.getByRole("dialog");
  const review = async () => {
    await page.getByRole("link", { name: "Create dataset" }).click();
    await dialog.locator('[name="name"]').fill("never");
    await dialog.getByRole("button", { name: "Preview creation" }).click();
    await expect(dialog.getByRole("button", { name: "Apply" })).toBeVisible();
  };
  const apply = () => dialog.getByRole("button", { name: "Apply" }).click();
  await page.route("**/changes/apply", (route) => route.abort(), { times: 1 });
  await review();
  await apply();
  await expect(dialog.getByRole("alert")).toContainText(
    "The outcome is unknown.",
  );
  await page.keyboard.press("Escape");
  await review();
  await page.context().clearCookies();
  await apply();
  await expect(dialog.locator("h1")).toHaveText("Sign in again");
  await expect(dialog).toHaveCount(1);
});

test("a change without a review never claims that nothing ran", async ({
  page,
}) => {
  const dialog = page.getByRole("dialog");
  await page.goto("/datasets/demo-media/vault?tab=sharing");
  await page.getByRole("link", { name: "Export over NFS" }).click();
  await dialog.locator('[name="read"]').fill("10.20.0.7");
  let release;
  const held = new Promise((resolve) => {
    release = resolve;
  });
  await page.route("**/shares/export", async (route) => {
    await held;
    await route.abort();
  });
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  // The loss is told although nobody waits at the dialog any more.
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  release();
  const alert = dialog.getByRole("alert");
  await expect(alert).toContainText("The outcome is unknown.");

  // A review alone changes nothing. Its button is on the page, so no dialog was open.
  await page.goto("/shares");
  await page.route("**/shares/restart-nfs", (route) => route.abort());
  await page.getByRole("button", { name: "Restart NFS server" }).click();
  await expect(alert).toContainText("Nothing ran.");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toBeHidden();
});

test("a property changes alone, several together in one review", async ({
  page,
}) => {
  const problems = watch(page);
  const dialog = page.getByRole("dialog");
  const media = "demo-media/exchange";
  await page.goto(`/datasets/${media}`);
  // A double click anywhere on the row opens the form, a single one does not.
  await page.locator('tr[data-property="atime"] td').nth(2).dblclick();
  const live = dialog.locator("[data-live-command]");
  await dialog.locator('[name="value"]').selectOption("off");
  await expect(dialog.locator('[name="action"][value="set"]')).toBeChecked();
  await expect(live).toHaveText(`/usr/sbin/zfs set -- atime=off ${media}`);
  // The form is about the property that it was opened for.
  await expect(dialog.locator('[name="quota"]')).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.locator("#edit-atime")).toBeFocused();
  await page.locator("#more-actions summary").click();
  await page.getByRole("link", { name: "Change properties" }).click();
  await dialog.locator('[name="atime"]').selectOption("off");
  await dialog.locator('[name="quota"]').fill("500G");
  await expect(live).toHaveText(
    `/usr/sbin/zfs set -- atime=off ${media}\n/usr/sbin/zfs set -- quota=500G ${media}`,
  );
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    `Review: change atime and quota on ${media}`,
  );
  await dialog.getByRole("button", { name: "Back to the form" }).click();
  await expect(dialog.locator('[name="quota"]')).toHaveValue("500G");
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog).toContainText("ran each command");
  // The result reaches the task list on its own.
  const result = page
    .locator('[data-task^="zino-"]')
    .filter({ hasText: "Change atime and quota" });
  await expect(result.locator('[data-field="target"]')).toHaveText(media);
  await expect(result).toHaveAttribute("data-state", "completed");
  await expect(result).toContainText("Zino (alice)");
  await page.keyboard.press("Escape");
  await expect(page.locator('tr[data-property="quota"]')).toContainText(
    "500.0 GiB",
  );
  expect(problems).toEqual([]);
});

test("a filesystem moves to a path of its own with a live command", async ({
  page,
}) => {
  const problems = watch(page);
  const dialog = page.getByRole("dialog");
  const guests = "demo-media/exchange";
  await page.goto(`/datasets/${guests}`);
  const row = page.locator('tr[data-property="mountpoint"]');
  await expect(row).toContainText("Inherited from demo-media");
  await page.locator("#edit-mountpoint").click();
  const live = dialog.locator("[data-live-command]");
  await expect(live).toHaveText(
    `/usr/sbin/zfs inherit -- mountpoint ${guests}`,
  );
  const path = dialog.getByLabel("mountpoint");
  await path.fill("/etc/exchange");
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.getByRole("alert")).toContainText(
    "belongs to the system",
  );
  await path.fill("/srv/exchange");
  await expect(live).toHaveText(
    `/usr/sbin/zfs set -- mountpoint=/srv/exchange ${guests}`,
  );
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    `Review: move ${guests} to /srv/exchange`,
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toContainText("Done:");
  await page.keyboard.press("Escape");
  await expect(row).toContainText("/srv/exchange");
  await expect(row).toContainText("Local");
  // Other tests expect it where it was.
  await page.locator("#edit-mountpoint").click();
  await path.fill("");
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toContainText("Done:");
  await page.keyboard.press("Escape");
  await expect(row).toContainText("Inherited from demo-media");
  expect(problems).toEqual([]);
});

test("existing files are rewritten, stopped and copied to a new record size", async ({
  page,
}) => {
  const problems = watch(page);
  const path = "/datasets/demo-media/downloads";
  await page.goto(path);
  await page.locator("#more-actions summary").click();
  await page.getByRole("button", { name: "Rewrite files" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs rewrite -r -x /srv/media/downloads",
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    "Started: rewrite the files of demo-media/downloads",
  );
  await dialog.getByRole("link", { name: "Close" }).click();
  // The page behind the dialog shows the work and offers to stop it.
  await expect(page.locator(".job")).toContainText("being rewritten");
  await page.locator(".job").getByRole("button", { name: "Stop" }).click();
  await expect(dialog.locator("h1")).toHaveText("Stopping");
  await dialog.getByRole("link", { name: "Close" }).click();
  const rows = page.locator("[data-task]");
  const row = rows.filter({ hasText: "Rewrite the files" });
  await expect(row.locator('[data-field="state"]')).toHaveText("cancelled");

  await page.locator("#edit-recordsize").click();
  await dialog.locator('[name="value"]').fill("1M");
  const command = dialog.locator("[data-live-command]");
  await expect(command).toContainText("recordsize=1M");
  await dialog.getByLabel("Also change existing files").check();
  // Another way to the same goal, which only the review can spell out.
  await expect(command).toBeHidden();
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.locator("h1")).toContainText("Review:");
  await expect(dialog.locator("[data-command]")).toContainText("rsync");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toContainText("Started:");
  await dialog.getByRole("link", { name: "Close" }).click();
  await toggle(page).click();
  const copy = rows.filter({ hasText: "Change the record size of" });
  await expect(copy.locator('[data-field="state"]')).toHaveText("completed", {
    timeout: 20_000,
  });
  await expect(copy).toContainText("demo-media/downloads-old");
  await page.goto(path);
  await expect(page.locator('[data-property="recordsize"]')).toContainText(
    "1.0 MiB",
  );
  await expect(treeLink(page, `${path}-old`)).toBeVisible();
  expect(problems).toEqual([]);
});

test("the menu and a snapshot lead to reviewed actions", async ({
  context,
  page,
}) => {
  const dialog = page.getByRole("dialog");
  const other = await context.newPage();
  await other.goto("/settings");
  await page.goto(photosPath);
  await page.locator("#more-actions summary").click();
  await expect(page.locator('[data-action="key"]')).toContainText(
    "This dataset is not encrypted.",
  );
  await page.getByRole("button", { name: "Destroy" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    "Review: destroy demo-media/photos",
  );
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "Take snapshot" }).click();
  await dialog.locator('[name="name"]').fill("menu");
  await dialog.getByRole("button", { name: "Preview snapshot" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toContainText("Done:");
  // The other open page hears of it without a reload.
  await expect(
    other
      .locator('[data-task^="zino-"][data-state="completed"]')
      .filter({ hasText: "Snapshot @menu" }),
  ).toContainText("Zino (alice)");
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: /^Snapshots/ }).click();
  await page
    .getByRole("link", { name: "demo-media/photos@menu", exact: true })
    .click();
  await dialog.getByText("Clone", { exact: true }).click();
  await dialog.locator('[name="target"]').fill("demo-media/from-menu");
  await dialog.getByRole("button", { name: "Preview clone" }).click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs clone -- demo-media/photos@menu demo-media/from-menu",
  );
});

test("selected snapshots are reviewed together in the dialog", async ({
  page,
}) => {
  const problems = watch(page);
  const dialog = page.getByRole("dialog");
  await page.goto("/datasets/demo-media/homes/sam?tab=snapshots");
  const rows = page.locator('[data-section="snapshots"] tbody tr');
  await expect(rows).toHaveCount(7);
  const destroy = page.getByRole("button", { name: "Destroy selected" });
  await destroy.click();
  await expect(dialog.getByRole("alert")).toContainText(
    "Tick at least one snapshot",
  );
  await page.keyboard.press("Escape");
  await page.getByLabel("Select daily-2026-12-12").check();
  await page.getByLabel("Select daily-2026-12-13").check();
  await destroy.click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs destroy -- 'demo-media/homes/sam@daily-2026-12-13,daily-2026-12-12'",
  );
  await expect(dialog.locator("ul[data-state]")).toContainText(
    "Estimated space reclaimed",
  );
  await dialog.locator('[name="confirm"]').fill("demo-media/homes/sam");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    "Done: destroy 2 snapshots of demo-media/homes/sam",
  );
  await page.keyboard.press("Escape");
  await expect(rows).toHaveCount(5);
  expect(problems).toEqual([]);
});

test("maintenance opens in the dialog and refreshes the pool page", async ({
  page,
}) => {
  const problems = watch(page);
  const dialog = page.getByRole("dialog");
  await page.goto("/pools/demo-backup");
  await page.getByRole("button", { name: "Start scrub" }).click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/sbin/zpool scrub -- demo-backup",
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: Start scrub");
  await dialog.getByRole("link", { name: "Close" }).click();
  const pause = page.locator("main").getByRole("button", {
    name: "Pause scrub",
  });
  await expect(pause).toBeVisible();
  // Leave the pool as the other tests expect it.
  await page
    .locator("main")
    .getByRole("button", { name: "Stop scrub" })
    .click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: Stop scrub");
  // The load of a device appears once it was sampled.
  await page.goto("/pools/demo-media");
  await expect
    .poll(async () => {
      await page.reload();
      return page.locator('tr[data-vdev="sda"] .activity path').count();
    })
    .toBe(1);
  expect(problems).toEqual([]);
});

test("closing the dialog cancels a review but not Apply", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  const slow = async (path, action) => {
    let release;
    const gate = new Promise((resolve) => (release = resolve));
    await page.route(
      path,
      async (route) => {
        await gate;
        await route.continue().catch(() => {});
      },
      { times: 1 },
    );
    const sent = page.waitForRequest(path);
    await action();
    await sent;
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    return release;
  };
  const fill = async (name) => {
    await page.getByRole("link", { name: "Create dataset" }).click();
    await dialog.locator('[name="name"]').fill(name);
  };
  const preview = () =>
    dialog.getByRole("button", { name: "Preview creation" }).click();
  await page.goto("/datasets/demo-media/exchange");
  await fill("dropped");
  const drop = await slow("**/changes/create", preview);
  drop();
  // The next dialog shows only its own content.
  await fill("kept");
  await expect(dialog.locator('[name="name"]')).toHaveValue("kept");
  await preview();
  await expect(dialog.getByRole("button", { name: "Apply" })).toBeVisible();
  const finish = await slow("**/changes/apply", () =>
    dialog.getByRole("button", { name: "Apply" }).click(),
  );
  const kept = page.locator(
    '#tree a[href="/datasets/demo-media/exchange/kept"]',
  );
  await expect(kept).toHaveCount(0);
  finish();
  await expect(dialog).toContainText("read the result back");
  await page.keyboard.press("Escape");
  await expect(kept).toBeVisible();
});

test("hidden tabs leave connections for the visible one", async ({
  context,
}) => {
  const setHidden = (page, hidden) =>
    page.evaluate((value) => {
      Object.defineProperty(document, "hidden", {
        configurable: true,
        value,
      });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
  const pages = [];
  for (let i = 0; i < 7; i += 1) {
    const page = await context.newPage();
    await page.goto("/", { timeout: 10_000 });
    await expect(page.locator("[data-stream]")).toHaveText("Live.");
    await setHidden(page, true);
    pages.push(page);
  }
  const [first] = pages;
  await setHidden(first, false);
  await expect(first.locator("[data-stream]")).toHaveText("Live.");
  await expect(
    first.locator('[data-metrics][data-stale="false"]'),
  ).toBeVisible();
});

test("without scripts the same creation completes on full pages", async ({
  browser,
}, { repeatEachIndex }) => {
  const child = `plain-${repeatEachIndex}`;
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto("/datasets/demo-media/exchange");
  await page.getByRole("link", { name: "Create dataset" }).click();
  await page.locator('[name="name"]').fill(child);
  await page.getByRole("button", { name: "Backups" }).click();
  await expect(page.locator('[name="name"]')).toHaveValue(child);
  await expect(page.locator('[name="compression"]')).toHaveValue("zstd");
  await page.getByRole("button", { name: "Preview creation" }).click();
  await expect(page.locator("[data-command]")).toHaveText(
    `/usr/sbin/zfs create -o compression=zstd -- demo-media/exchange/${child}`,
  );
  await page.getByRole("button", { name: "Apply" }).click();
  await page.getByRole("link", { name: "Open dataset" }).click();
  await expect(page).toHaveURL(`/datasets/demo-media/exchange/${child}`);
  // Branches fold and unavailable actions explain themselves natively.
  await page.locator('[data-branch="demo-media/homes"] summary').click();
  await expect(treeLink(page, "/datasets/demo-media/homes/alex")).toBeHidden();
  await page.locator("#more-actions summary").click();
  await expect(page.getByText("This dataset is not encrypted.")).toBeVisible();
  await context.close();
});

test("a slow answer shows on what waits for it, and Apply runs once", async ({
  page,
}) => {
  const dialog = page.getByRole("dialog");
  const hold = async (path, answer = (route) => route.continue()) => {
    let release;
    const gate = new Promise((resolve) => (release = resolve));
    await page.route(
      path,
      async (route) => {
        await gate;
        await answer(route);
      },
      { times: 1 },
    );
    return release;
  };
  // What the line of an element looks like: its delay, and where it would be seen.
  const line = (locator, pseudo) =>
    locator.evaluate((element, pseudo) => {
      const { content, animationName, animationDelay, opacity } =
        getComputedStyle(element, pseudo);
      return content === "none"
        ? null
        : { animationName, animationDelay, opacity };
    }, pseudo);
  const running = {
    animationName: "busy",
    animationDelay: "0.2s",
    opacity: "1",
  };
  const workspace = page.locator("#workspace");
  await page.goto("/datasets/demo-media/exchange");
  expect(await line(workspace, "::before")).toBeNull();

  // A page change shows at the top of the workspace.
  let release = await hold("**/datasets/demo-media/photos");
  await page.locator('#tree a[href="/datasets/demo-media/photos"]').click();
  await expect(workspace).toHaveAttribute("aria-busy", "true");
  expect(await line(workspace, "::before")).toEqual(running);
  release();
  await expect(page.locator("h1")).toContainText("photos");
  await expect(workspace).not.toHaveAttribute("aria-busy");
  await page.goBack();
  await expect(page).toHaveURL(/exchange$/);
  await expect(page.locator("[aria-busy]")).toHaveCount(0);

  // A review shows on the pressed button and in the dialog, without moving anything.
  await page.getByRole("link", { name: "Create dataset" }).click();
  await dialog.locator('[name="name"]').fill("slow");
  const preview = dialog.getByRole("button", { name: "Preview creation" });
  const before = await preview.boundingBox();
  release = await hold("**/changes/create");
  await preview.click();
  await expect(preview).toHaveAttribute("aria-busy", "true");
  await expect(page.locator("#dialog-body")).toHaveAttribute(
    "aria-busy",
    "true",
  );
  expect(await line(preview, "::after")).toEqual(running);
  expect(await preview.boundingBox()).toEqual(before);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect
    .poll(() => line(preview, "::after"))
    .toEqual({ animationName: "hold", animationDelay: "0s", opacity: "1" });
  await page.emulateMedia({ reducedMotion: null });
  release();

  // Neither a second press nor a lost connection sends Apply again.
  const apply = dialog.getByRole("button", { name: "Apply" });
  await expect(apply).toBeVisible();
  await expect(page.locator("[aria-busy]")).toHaveCount(0);
  let sent = 0;
  page.on("request", (request) => {
    if (request.url().endsWith("/changes/apply")) sent += 1;
  });
  release = await hold("**/changes/apply", (route) => route.abort());
  await apply.click();
  await expect(apply).toHaveAttribute("aria-busy", "true");
  await apply.click();
  await apply.press("Enter");
  release();
  await expect(dialog.getByRole("alert")).toContainText(
    "The outcome is unknown.",
  );
  await expect(page.locator("[aria-busy]")).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(sent).toBe(1);
});

test("a refusal quotes the command below Zino's own words", async ({
  page,
}) => {
  const problems = watch(page);
  // Nothing is half covered by a scrolling edge, which axe would report.
  await page.setViewportSize({ width: 1280, height: 1600 });
  await page.goto("/changes/snapshot?dataset=demo-media/exchange");
  const form = page.locator('[data-form="snapshot"]');
  await form.locator('input[name="name"]').fill("refused");
  await form.getByRole("button", { name: "Preview snapshot" }).click();
  await page.getByRole("button", { name: "Apply" }).click();
  const main = page.locator("main");
  await expect(main.locator('[data-reason="command_failed"]')).toBeVisible();
  const text =
    "cannot create snapshot [1m'demo-media/exchange@refused'\n<b>out of space</b>";
  const quoted = main.locator("[data-native]");
  await expect(quoted).toHaveText(text);
  await expect(quoted.locator("*")).toHaveCount(0);
  await expect(main).toContainText("Native error, only its last 4 KiB:");
  // Below, never instead of it.
  const top = async (part) => (await part.boundingBox()).y;
  expect(await top(quoted)).toBeGreaterThan(
    await top(main.locator("[data-reason]")),
  );
  await toggle(page).click();
  const task = page
    .locator('[data-task^="zino-"]')
    .filter({ hasText: "demo-media/exchange@refused" });
  await expect(task.first().locator("[data-native]")).toHaveText(text);
  await barriers(page, "a quoted error");
  expect(problems).toEqual([]);
});
