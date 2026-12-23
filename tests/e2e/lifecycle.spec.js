// Comparison, file restore, destruction and rollback, without scripts.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

async function preview(page, dataset, action, snapshot, recursive = false) {
  const tab = action === "destroy-dataset" ? "summary" : "snapshots";
  await page.goto(`/datasets/${dataset}?tab=${tab}`);
  const form = page.locator(`[data-form="${action}"]`);
  if (snapshot) await form.locator("select").selectOption(snapshot);
  if (recursive) await form.getByRole("checkbox").check();
  await form.getByRole("button").click();
}

async function apply(page, exactName) {
  await page.locator('[name="confirm"]').fill(exactName);
  await page.getByRole("button", { name: "Apply" }).click();
}

async function blocked(page, message) {
  await expect(page.locator("main")).toContainText(message);
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);
}

async function previewRestore(page, path, name) {
  await page.goto("/datasets/tank/media/docs?tab=snapshots");
  const form = page.locator('[data-form="restore"]');
  await form
    .getByLabel("Restore from snapshot")
    .selectOption("tank/media/docs@recovery");
  await form.getByLabel("File path relative to the snapshot").fill(path);
  await form.getByLabel("New filename in the same directory").fill(name);
  await form.getByRole("button", { name: "Preview file restore" }).click();
}

async function refused(page, reason) {
  await expect(page.getByRole("alert")).toContainText(reason);
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);
}

async function restore(page) {
  for (const [source, target, reason] of [
    ["remove-me", "sample.txt", "destination already exists"],
    ["link", "restore-link", "Could not safely open"],
    ["project", "restore-directory", "Could not safely open"],
    ["privileged", "restore-privileged", "setuid or setgid"],
    ["huge", "restore-huge", "exceeds the 1 GiB restore limit"],
    ["project/file", "restore-crossing", "mount crossings"],
    ["closed/file", "restore-closed", "cannot create files in the target"],
  ]) {
    await previewRestore(page, source, target);
    await refused(page, reason);
  }
  await previewRestore(page, "../sample.txt", "restore-outside");
  await expect(page.locator("body")).toContainText("Do not use absolute paths");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);

  await previewRestore(page, "remove-me", "race");
  await expect(page.locator("ul[data-state]")).toContainText(
    "Target in the live filesystem: race",
  );
  step("restore-race");
  await page.getByRole("button", { name: "Apply" }).click();
  await refused(page, "destination already exists");

  await previewRestore(page, "remove-me", "remove-me.restored");
  await expect(page.locator("ul[data-state]")).toContainText(
    "Size: 13 B (13 bytes)",
  );
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText(
    "Done: restore remove-me as remove-me.restored",
  );
  await expect(page.locator("main")).toContainText("verified 13 bytes");
  const root = step("observe").restored;
  expect(root.copy).toBe("saved report\n");
  expect(root.race).toBe("not replaced\n");
  expect(root.copy_stat).toBe(root.snapshot_stat);
}

test("comparison, restore, destruction and rollback match native state", async ({
  browser,
}) => {
  test.setTimeout(240000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  const media = "tank/media";
  const old = `${media}/old`;
  const docs = `${media}/docs`;
  const before = `${docs}@before`;
  const latest = `${docs}@latest`;
  const clean = `${media}@clean`;
  const child = `${media}/photos@clean`;
  const state = page.locator("ul[data-state]");
  const alert = page.getByRole("alert");
  const heading = page.locator("h1");

  await page.goto(`/datasets/${docs}?tab=snapshots`);
  const comparison = page.locator('[data-form="compare"]');
  await comparison.getByLabel("From snapshot").selectOption(before);
  await comparison.getByLabel("Compare with").selectOption(latest);
  await comparison.getByRole("button").click();
  await expect(heading).toHaveText(`Compare ${before} with ${latest}`);
  for (const change of [
    "Added: added name",
    "Removed: remove-me",
    "Modified: sample.txt",
    "Renamed: from-name → to-name",
  ]) {
    await expect(state).toContainText(change);
  }
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);

  await page.goto(`/datasets/${docs}?tab=snapshots`);
  await comparison.getByLabel("From snapshot").selectOption(latest);
  await comparison.getByRole("button").click();
  await expect(heading).toHaveText(`Compare ${latest} with the live dataset`);
  await expect(state).toContainText("Modified: sample.txt");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);

  await restore(page);

  await preview(page, media, "destroy-snapshot", `${media}@browser`);
  await blocked(page, `dependent clones: ${media}/check`);
  await preview(page, `${media}/marked`, "destroy-dataset");
  await blocked(
    page,
    `Would remove replication bookmarks: ${media}/marked#send`,
  );
  await preview(page, `${media}/last-clone`, "destroy-dataset");
  await blocked(
    page,
    `The clone's origin ${media}/deferred@send is deferred for deletion`,
  );

  await preview(page, old, "destroy-dataset");
  await expect(state).toContainText(`${old}@one`);
  await expect(state).toContainText(`${old}@two`);
  await apply(page, `${old}-wrong`);
  await expect(alert).toContainText("The typed name did not match");
  await expect(page.locator('[name="confirm"]')).toHaveValue("");
  await apply(page, old);
  await expect(heading).toHaveText(`Done: destroy ${old}`);
  const gone = step("observe");
  expect(gone.datasets.datasets[old]).toBeUndefined();
  expect(gone.snapshots.datasets[`${old}@one`]).toBeUndefined();
  expect(gone.snapshots.datasets[`${old}@two`]).toBeUndefined();
  expect(
    Object.keys(gone.snapshots.datasets)
      .filter((name) => name.startsWith(`${docs}@`))
      .sort(),
  ).toEqual([before, latest, `${docs}@recovery`]);

  await preview(page, media, "destroy-snapshot", clean, true);
  await expect(state).not.toContainText(child);
  step("add-snapshot");
  await apply(page, clean);
  await expect(alert).toContainText("changed after the preview");
  const stillThere = step("observe").snapshots.datasets;
  expect(stillThere[clean]).toBeDefined();
  expect(stillThere[child]).toBeDefined();
  await preview(page, media, "destroy-snapshot", clean, true);
  await expect(state).toContainText(child);
  await apply(page, clean);
  await expect(heading).toContainText(`Done: destroy ${clean}`);
  const removed = step("observe").snapshots.datasets;
  expect(removed[clean]).toBeUndefined();
  expect(removed[child]).toBeUndefined();

  await preview(page, docs, "rollback", before);
  await blocked(page, `${latest}: 1 user hold(s)`);
  await preview(page, docs, "rollback", latest);
  await expect(page.locator("main")).toContainText(
    "Data written after the selected snapshot will be lost",
  );
  await apply(page, latest);
  await expect(heading).toHaveText(`Done: roll back to ${latest}`);
  const latestResult = step("release");
  expect(latestResult.rollback).toBe("latest\n");
  expect(latestResult.snapshots.datasets[latest]).toBeDefined();

  await preview(page, docs, "rollback", before);
  await expect(state).toContainText(`Remove snapshot: ${latest}`);
  step("add-bookmark");
  await apply(page, before);
  await blocked(page, `Would remove replication bookmarks: ${docs}#send`);
  const intact = step("remove-bookmark");
  expect(intact.rollback).toBe("latest\n");
  expect(intact.snapshots.datasets[latest]).toBeDefined();
  await preview(page, docs, "rollback", before);
  await apply(page, before);
  await expect(heading).toHaveText(`Done: roll back to ${before}`);
  const previous = step("observe");
  expect(previous.rollback).toBe("before\n");
  expect(previous.snapshots.datasets[latest]).toBeUndefined();

  await preview(page, `${media}/busy`, "destroy-dataset");
  await apply(page, `${media}/busy`);
  await expect(alert).toContainText("zfs reported a failure");
  expect(step("observe").datasets.datasets[`${media}/busy`]).toBeDefined();
  await page.close();
});
