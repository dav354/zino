// Changes to the ZFS module, on the invented NAS. Their tasks stay in the panel, so this file runs
// after panel.spec.js.
const { test, expect } = require("@playwright/test");

test("a value goes through the form, the draft and the review", async ({
  page,
}) => {
  const dialog = page.getByRole("dialog");
  const draft = page.getByRole("group", { name: "Draft of parameters" });
  const row = page.locator(
    '[data-section="parameters"] [data-parameter="zfs_txg_history"]',
  );
  const close = () => dialog.getByRole("link", { name: "Close" }).click();
  const button = (name) => dialog.getByRole("button", { name });
  const applied = async () => {
    await close();
    await draft.getByRole("button", { name: "Review" }).click();
    await button("Apply").click();
    await expect(dialog.locator("h1")).toHaveText("Done: change parameters");
    await close();
    await expect(draft).toHaveCount(0);
  };
  await page.goto("/host");
  const before = (await row.locator("td").nth(1).textContent()).trim();
  const link = row.getByRole("link", { name: "zfs_txg_history" });
  await link.click();
  await expect(dialog).toContainText("keep it from starting");
  await dialog.getByLabel("Value").fill("many");
  await button("Save in the draft").click();
  await expect(dialog.getByRole("alert")).toContainText("a whole number");
  await dialog.getByLabel("Value").fill("50");
  await button("Save in the draft").click();
  await expect(dialog.locator("h1")).toHaveText("Saved in the draft");
  await applied();
  await expect(row).toContainText("zino.conf");
  await expect(row.locator("td").nth(1)).toHaveText("50");

  // Leave the NAS as it was for the other tests.
  await link.click();
  await dialog.getByLabel("Value").fill(before);
  await button("Save in the draft").click();
  await applied();
  await link.click();
  await button("Reset").click();
  await applied();
  await expect(row).not.toContainText("zino.conf");
  await expect(row.locator("td").nth(1)).toHaveText(before);
});
