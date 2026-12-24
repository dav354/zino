// The shares of the invented NAS, across the host and at one dataset.
const { test, expect } = require("@playwright/test");

test("a share leads to its dataset and back to all shares", async ({
  page,
}) => {
  await page.goto("/");
  const all = page.getByRole("link", { name: "Shares" });
  await all.click();
  await expect(all).toHaveAttribute("aria-current", "page");
  const main = page.locator("main");
  await expect(main.locator("tbody tr")).toHaveCount(7);
  await main.getByRole("columnheader", { name: "State" }).click();
  await expect(main.locator("tbody tr").first()).toContainText("Active");
  await main.getByRole("link", { name: "demo-media/photos" }).click();
  await expect(page).toHaveURL("/datasets/demo-media/photos?tab=sharing");
  await expect(main.locator("tbody tr")).toHaveCount(1);
  await expect(main.locator("tbody tr")).toContainText("alex (write)");
  await page.goBack();
  await expect(main.locator("tbody tr")).toHaveCount(7);
});

const vault = "/datasets/demo-media/vault?tab=sharing";
const path = "/srv/media/vault";
const options = "sync,root_squash,sec=sys,no_subtree_check,mountpoint";

test("an export goes through the form, the draft and the review", async ({
  page,
}) => {
  const problems = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  const dialog = page.getByRole("dialog");
  const draft = page.getByRole("group", { name: "Draft" });
  const lines = dialog.locator("[data-difference]");
  const close = () => dialog.getByRole("link", { name: "Close" }).click();
  await page.goto(vault);
  await page.getByRole("link", { name: "Export over NFS…" }).click();
  const write = dialog.getByLabel("May read and write");
  await write.fill("10.20.0.300");
  await expect(dialog.locator("[data-live-command]")).toHaveText(
    `${path} 10.20.0.300(rw,${options})`,
  );
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await expect(dialog.getByRole("alert")).toContainText("10.20.0.300");
  await write.fill("10.20.0.15");
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await expect(dialog.locator("h1")).toHaveText("Saved in the draft");
  await close();
  // Every page now asks for the review, also one that was not reloaded.
  await expect(draft).toContainText("1 change to shares not applied yet");
  await page.locator('#tree a[href="/pools/demo-media"]').click();
  await expect(page).toHaveURL("/pools/demo-media");
  await draft.getByRole("button", { name: "Review" }).click();
  await expect(lines).toHaveText(`+ ${path} 10.20.0.15(rw,${options})`);
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: change NFS exports");
  await close();
  await expect(draft).toHaveCount(0);
  await expect(
    page
      .locator('[data-task^="zino-"]')
      .filter({ hasText: "Change NFS exports" }),
  ).toHaveAttribute("data-state", "completed");

  // Take it back from the list of all shares, once in vain.
  await page.goto("/shares");
  const row = page.locator("main tbody tr").filter({ hasText: path });
  await expect(row).toContainText("Zino");
  const remove = row.getByRole("button", { name: `Stop exporting ${path}` });
  await remove.click();
  await close();
  await draft.getByRole("button", { name: "Discard" }).click();
  await expect(draft).toHaveCount(0);
  await remove.click();
  await dialog.getByRole("button", { name: "Review changes" }).click();
  await expect(lines).toHaveText(`- ${path} 10.20.0.15(rw,${options})`);
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: change NFS exports");
  await close();
  await expect(row).toHaveCount(0);
  expect(problems).toEqual([]);
});

test("the owner of a top directory is chosen by name", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  await page.goto(vault);
  await page.getByRole("link", { name: "Owner and permissions…" }).click();
  await dialog.locator('[name="owner"]').selectOption("alex (1000)");
  await dialog.locator('[name="group"]').selectOption("family (1100)");
  await dialog.getByLabel("Group may").selectOption("read and write");
  await dialog.getByLabel("Others may").selectOption("no access");
  await dialog.getByLabel("Pass on the group").check();
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    `chown 1000:1100 ${path}\nchmod 2770 ${path}`,
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: change owner");
  await dialog.getByRole("link", { name: "Close" }).click();
  await page.getByRole("link", { name: "Owner and permissions…" }).click();
  await expect(dialog).toContainText(
    "Now: owner alex (1000), group family (1100), mode 2770",
  );
});
