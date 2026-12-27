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

  // Leave the NAS as it was for the other tests. Enter saves, although Reset stands first.
  await link.click();
  const [reset, save] = await Promise.all(
    ["Reset", "Save in the draft"].map((name) => button(name).boundingBox()),
  );
  expect(reset.x).toBeLessThan(save.x);
  await dialog.getByLabel("Value").fill(before);
  await dialog.getByLabel("Value").press("Enter");
  await expect(dialog.locator("h1")).toHaveText("Saved in the draft");
  await close();
  // One change can leave the draft, and the others stay.
  const drafted = page.locator('[data-section="draft"] tbody tr');
  await page.goto("/host/change?name=zfs_txg_timeout");
  await page.getByLabel("Value").fill("7");
  await page.getByRole("button", { name: "Save in the draft" }).click();
  await page.goto("/host");
  await expect(drafted).toHaveCount(2);
  await page
    .getByRole("button", { name: "Remove zfs_txg_timeout from the draft" })
    .click();
  await expect(drafted).toHaveCount(1);
  await expect(drafted).toContainText("zfs_txg_history");
  await draft.getByRole("button", { name: "Review" }).click();
  await button("Apply").click();
  await expect(dialog.locator("ul[data-state]")).toContainText(
    `zfs_txg_history: 50 → ${before}`,
  );
  await close();
  await expect(draft).toHaveCount(0);
  await link.click();
  await button("Reset").click();
  await applied();
  await expect(row).not.toContainText("zino.conf");
  await expect(row.locator("td").nth(1)).toHaveText(before);
});
