// What maintains the invented NAS by itself, without a way to change it.
const { test, expect } = require("@playwright/test");

test("schedules are found from the tree, the pool and the dataset", async ({
  page,
}) => {
  const table = page.locator('main [data-section="schedules"]');
  await page.goto("/");
  await page.locator("#tree").getByRole("link", { name: "Schedules" }).click();
  await expect(page).toHaveURL(/\/schedules$/);
  await expect(page.locator("h1")).toHaveText("Schedules");
  await expect(
    page.locator("#tree").getByRole("link", { name: "Schedules" }),
  ).toHaveAttribute("aria-current", "page");
  const failed = table.locator('[data-schedule="usb-disk.timer"]');
  await expect(failed).toContainText("failed");
  await expect(failed).toContainText("Pool not imported");
  await expect(failed).toContainText("External");
  await expect(
    table.locator("tbody").locator("button, form, input"),
  ).toHaveCount(0);

  await table.getByRole("link", { name: "demo-backup" }).click();
  await expect(page).toHaveURL(/\/pools\/demo-backup$/);
  await expect(table.locator("tbody tr")).toHaveCount(2);

  await page.goto("/datasets/demo-media/homes/alex");
  await page
    .getByRole("navigation", { name: "Dataset", exact: true })
    .getByRole("link", { name: "Schedules" })
    .click();
  await expect(page).toHaveURL(/tab=schedules$/);
  await expect(table.locator("tbody tr")).toHaveCount(1);
  await expect(table).toContainText("demo-media/homes and everything below");
  await page.goto("/datasets/demo-media/library?tab=schedules");
  await expect(page.locator("[data-lacking]")).toHaveText(
    "No schedule takes snapshots of this dataset.",
  );
});
