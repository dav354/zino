// Comparison, file restore, destruction and rollback, without and with scripts.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

// Unfold one action of a snapshot, on its page or with scripts in the dialog.
async function open(page, snapshot, action) {
  await page.goto(`/datasets/${snapshot.split("@")[0]}?tab=snapshots`);
  await page.getByRole("link", { name: snapshot, exact: true }).click();
  await page.locator(`#${action} summary`).click();
  return page.locator(`[data-form="${action}"]`);
}

async function preview(page, dataset, action, snapshot, recursive = false) {
  if (action === "destroy-dataset") {
    await page.goto(`/datasets/${dataset}`);
    await page.locator("#more-actions summary").click();
    await page.getByRole("button", { name: "Destroy" }).click();
    return;
  }
  const form = await open(page, snapshot, action);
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

async function done(page, what) {
  await expect(page.locator("h1").last()).toHaveText(`Done: ${what}`);
}

const recovery = "tank/media/docs@recovery";

async function previewRestore(page, path, name, snapshot = recovery) {
  const form = await open(page, snapshot, "restore");
  await form.getByLabel("File path").fill(path);
  await form.getByLabel("New filename").fill(name);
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
    [
      "private/open/file",
      "restore-hidden",
      "cannot create files in the target",
    ],
  ]) {
    await previewRestore(page, source, target);
    await refused(page, reason);
  }
  await previewRestore(page, "../sample.txt", "restore-outside");
  await refused(page, "without parts such as");
  // A wrong path comes back to the form, with everything that was entered.
  await previewRestore(page, "/etc/passwd", "restore-outside");
  await refused(page, "This path is not in the dataset, which is mounted at");
  await expect(page.getByLabel("File path")).toHaveValue("/etc/passwd");
  await previewRestore(page, "never-there", "restore-missing");
  await refused(page, "The snapshot has no file at this path.");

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

  // As a file manager copies it. The new name is the day of the snapshot.
  await previewRestore(page, "/mnt/media/docs/remove-me", "");
  await expect(page.locator("ul[data-state]")).toContainText(
    /Target in the live filesystem: remove-me \(\d/,
  );
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1").last()).toContainText(
    /^Done: restore remove-me as remove-me \(/,
  );

  // Its mode shows the mask instead of the group, and an ACL denies a group what others get.
  await previewRestore(page, "shared", "shared.restored");
  await expect(page.locator("ul[data-state]")).toContainText("mode 0600");
  await page.getByRole("button", { name: "Apply" }).click();
  await done(page, "restore shared as shared.restored");
  const root = step("observe").restored;
  expect(root.copy).toBe("saved report\n");
  expect(root.dated).toEqual([
    expect.stringMatching(/^remove-me \(\d{1,2} [A-Z][a-z]{2}( \d{4})?\)$/),
  ]);
  expect(root.race).toBe("not replaced\n");
  expect(root.copy_stat).toBe(root.snapshot_stat);
  expect(root.shared).toEqual(["664", "600"]);
}

async function withoutHelper(page) {
  const row = (name) =>
    page.locator('[data-section="snapshots"] tbody tr', { hasText: name });
  await page.goto("/datasets/tank/media/docs?tab=snapshots");
  await expect(row("@latest")).toHaveAttribute("data-holds", "1");
  await expect(row("@before")).toHaveAttribute("data-holds", "0");
  // Each of them alone would free next to nothing, because they share a deleted file.
  await page.goto("/datasets/tank/media/many?tab=snapshots");
  const space = row("@a").locator("td[data-bytes]");
  await expect(space).toHaveCount(1);
  expect(Number(await space.getAttribute("data-bytes"))).toBeLessThan(1 << 20);
  await page.goto("/datasets/tank/media?tab=snapshots");
  await expect(row("@browser")).toContainText("tank/media/check");
  await page.goto("/datasets/tank/media/check");
  await expect(page.locator("main")).toContainText("tank/media@browser");
  await expect(page.locator('main [href^="/changes/"]')).toHaveCount(0);
}

// The main path once more, in dialogs, on a dataset of its own.
async function withScripts(browser) {
  const page = await browser.newPage();
  await signIn(page);
  const name = "tank/media/scripted";
  const first = `${name}@first`;
  const compare = async () => {
    const form = await open(page, first, "compare");
    await form.getByRole("button").click();
    await expect(page.locator("dialog h1")).toHaveText(
      `Compare ${first} with the live dataset`,
    );
    return page.getByRole("dialog");
  };
  await previewRestore(page, "note", "note.restored", first);
  await page.getByRole("button", { name: "Apply" }).click();
  await done(page, "restore note as note.restored");
  const changes = await compare();
  await expect(changes).toContainText("Removed: note");
  await expect(changes).toContainText("Added: note.restored");

  await preview(page, name, "rollback", first);
  await apply(page, first);
  await done(page, `roll back to ${first}`);
  await expect(await compare()).toContainText("No changed paths.");

  await preview(page, name, "destroy-dataset");
  await apply(page, name);
  await done(page, `destroy ${name}`);
  expect(step("observe").datasets.datasets[name]).toBeUndefined();
  await page.close();
}

test("comparison, restore, destruction and rollback match native state", async ({
  browser,
}) => {
  test.setTimeout(240000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  await withoutHelper(page);
  step("helper");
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

  let comparison = await open(page, before, "compare");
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

  comparison = await open(page, latest, "compare");
  await comparison.getByRole("button").click();
  await expect(heading).toHaveText(`Compare ${latest} with the live dataset`);
  await expect(state).toContainText("Modified: sample.txt");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);

  await restore(page);

  await preview(page, media, "destroy-snapshot", `${media}@browser`);
  await blocked(page, `dependent clones: ${media}/check`);
  await preview(page, docs, "destroy-snapshot", latest);
  await blocked(page, "1 user hold(s)");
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

  const many = `${media}/many`;
  const freed = async (names) => {
    await page.goto(`/datasets/${many}?tab=snapshots`);
    for (const name of names) await page.getByLabel(`Select ${name}`).check();
    await page.getByRole("button", { name: "Destroy selected" }).click();
    const text = await state.textContent();
    return Number(/reclaimed: .*\((\d+) bytes\)/.exec(text)[1]);
  };
  expect(await freed(["a"])).toBeLessThan(1 << 20);
  expect(await freed(["c"])).toBeLessThan(1 << 20);
  expect(await freed(["a", "c"])).toBeGreaterThan(8 << 20);
  await apply(page, many);
  await expect(heading).toHaveText(`Done: destroy 2 snapshots of ${many}`);
  const kept = Object.keys(step("observe").snapshots.datasets);
  expect(kept.filter((name) => name.startsWith(`${many}@`))).toEqual([
    `${many}@kept`,
  ]);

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
  await withScripts(browser);
});
