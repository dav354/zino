const { expect } = require("@playwright/test");

async function preview(page, path, name) {
  await page.goto("/datasets/tank/media/docs");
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

async function restore(page, step) {
  for (const [source, target, reason] of [
    ["remove-me", "sample.txt", "destination already exists"],
    ["link", "restore-link", "Could not safely open"],
    ["project", "restore-directory", "Could not safely open"],
    ["privileged", "restore-privileged", "setuid or setgid"],
    ["huge", "restore-huge", "exceeds the 1 GiB restore limit"],
    ["project/file", "restore-crossing", "mount crossings"],
    ["closed/file", "restore-closed", "cannot create files in the target"],
  ]) {
    await preview(page, source, target);
    await refused(page, reason);
  }
  await preview(page, "../sample.txt", "restore-outside");
  await expect(page.locator("body")).toContainText("Do not use absolute paths");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);

  await preview(page, "remove-me", "race");
  await expect(page.locator("ul[data-state]")).toContainText(
    "Target in the live filesystem: race",
  );
  step("lifecycle-restore-race");
  await page.getByRole("button", { name: "Apply" }).click();
  await refused(page, "destination already exists");

  await preview(page, "remove-me", "remove-me.restored");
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

module.exports = { restore };
