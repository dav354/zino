const { test, expect } = require("@playwright/test");

const photos = "/datasets/demo-media/photos";
const library = "/datasets/demo-media/library";

test("a hidden tree gives its width back, also after navigation and reload", async ({
  page,
}) => {
  await page.goto(photos);
  const tree = page.locator("#tree");
  const toggle = page.locator("#tree-toggle");
  await page.locator("#tree-resize").press("ArrowRight");
  const width = (await tree.boundingBox()).width;
  const main = page.locator("main");
  const before = (await main.boundingBox()).width;
  await toggle.click();
  await expect(tree).toBeHidden();
  await expect(page.locator("#tree-resize")).toBeHidden();
  expect((await main.boundingBox()).width).toBeGreaterThanOrEqual(
    before + width - 1,
  );
  await main.getByRole("link", { name: "Snapshots" }).first().click();
  await expect(page).toHaveURL(/tab=snapshots/);
  await page.reload();
  await expect(tree).toBeHidden();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.locator("#tree-fold summary").click();
  await expect(tree.locator(`a[href="${library}"]`)).toBeVisible();
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(tree).toBeHidden();
  await toggle.click();
  expect((await tree.boundingBox()).width).toBe(width);
});

test("a filter shows matching paths through closed branches and restores the fold", async ({
  page,
}) => {
  await page.goto(photos);
  const tree = page.locator("#tree");
  const filter = tree.getByRole("searchbox");
  const row = tree.locator(`a[href="${library}/films"]`);
  await tree.locator('[data-branch="demo-media/library"] summary').click();
  await expect(row).toBeHidden();
  await filter.fill("LIBRARY/films");
  await expect(row).toBeVisible();
  await expect(tree.locator(".branch:visible")).toHaveCount(3);
  await expect(tree.locator("output")).toHaveText("1 match");
  await filter.fill("not-a-dataset");
  await expect(tree.locator("output")).toHaveText("No matches");
  await expect(tree.locator("#host-pages")).toBeVisible();
  await filter.press("Escape");
  await expect(row).toBeHidden();
  await expect(tree.locator(`a[href="${library}"]`)).toBeVisible();
});

test("the keyboard can switch siblings without a tree", async ({ page }) => {
  await page.goto(`${library}/films`);
  await page.locator("#tree-toggle").click();
  const browse = page.getByRole("button", {
    name: "Browse children of demo-media/library",
  });
  await browse.press("Enter");
  const menu = page.locator("#destinations");
  await expect(menu.getByText("films")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(browse).toBeFocused();
  await browse.press("Enter");
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByText("music")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(`${library}/music`);
  await expect(page.locator("#tree")).toBeHidden();
  await page.goBack();
  await expect(page).toHaveURL(`${library}/films`);
  await expect(browse).toHaveCount(1);
});

test.describe("direct links without scripts", () => {
  test.use({ javaScriptEnabled: false });
  test("listed memberships work both ways", async ({ page }) => {
    await page.goto("/accounts");
    await page
      .locator('[id="account:alex"]')
      .getByRole("link", { name: "family" })
      .click();
    await page.locator("tr:target").getByRole("link", { name: "alex" }).click();
    await expect(page.locator("tr:target")).toHaveAttribute(
      "id",
      "account:alex",
    );
  });
  test("shares and schedules link to their dataset tab and back", async ({
    page,
  }) => {
    for (const [listing, tab, dataset] of [
      ["shares", "sharing", photos],
      ["schedules", "schedules", "/datasets/demo-media/homes"],
    ]) {
      await page.goto(`/${listing}`);
      await page
        .locator(`main a[data-resource][href="${dataset}?tab=${tab}"]`)
        .first()
        .click();
      await expect(page).toHaveURL(`${dataset}?tab=${tab}`);
      await page.locator(`main a[href="/${listing}"]`).first().click();
      await expect(page).toHaveURL(`/${listing}`);
    }
    await expect(
      page.locator('[data-schedule="usb-disk.timer"] a[data-resource]'),
    ).toHaveCount(0);
  });
});
