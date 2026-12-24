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
