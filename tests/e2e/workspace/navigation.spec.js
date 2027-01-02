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

test("a long host name takes no second line from the page", async ({
  page,
}) => {
  await page.setViewportSize({ width: 400, height: 800 });
  await page.goto("/");
  const header = page.locator("header");
  const named = async (name) => {
    await page.locator(".host").evaluate((e, text) => {
      e.textContent = text;
    }, name);
    return (await header.boundingBox()).height;
  };
  expect(await named("storage-server-of-the-family")).toBe(await named("nas"));
  await named("storage-server-of-the-family");
  await expect(page.getByPlaceholder("Find resources")).toBeInViewport({
    ratio: 1,
  });
  await expect(header.locator(".menu")).toBeInViewport({ ratio: 1 });
  const wide = await page.evaluate(
    () => document.documentElement.scrollWidth > innerWidth,
  );
  expect(wide).toBe(false);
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

test("search jumps to a path or a disk and stays out of text fields", async ({
  page,
}) => {
  await page.goto("/");
  const find = page.locator("#find-resource");
  const menu = page.locator("#destinations");
  await page.locator("#tree-filter input").press("/");
  await expect(find).not.toBeFocused();
  await page.locator("#tree-toggle").click();
  await page.keyboard.press("/");
  await expect(find).toBeFocused();
  await find.fill("demo-media/library");
  await find.press("Enter");
  await expect(page).toHaveURL(library);
  await find.fill("disk");
  await expect(menu.locator('a[href*="/disks/"]').first()).toBeVisible();
  await find.press("Escape");
  await expect(menu).toBeHidden();
  await expect(page).toHaveURL(library);
  await find.fill("disk");
  await menu.locator('a[href*="/disks/"]').first().click();
  await expect(page).toHaveURL(/\/disks\/\d+$/);
});

test("additional search reads only on request and distinguishes failed listings", async ({
  page,
}) => {
  const requests = [];
  await page.route(/\/(shares|accounts|schedules)$/, async (route) => {
    const path = new URL(route.request().url()).pathname;
    requests.push(path);
    if (path === "/shares") await route.fulfill({ status: 503 });
    else await route.continue();
  });
  await page.goto(photos);
  await page.locator("#find-resource").fill("alex");
  expect(requests).toEqual([]);
  const menu = page.locator("#destinations");
  await menu.getByRole("button", { name: /Also search/ }).click();
  await expect(menu).toContainText("Incomplete listings: Shares");
  await page.locator("#find-resource").fill("family");
  await expect(
    menu.getByText("Group · family", { exact: false }),
  ).toBeVisible();
  expect(requests.sort()).toEqual(["/accounts", "/schedules", "/shares"]);
  await menu.getByText("Group · family", { exact: false }).click();
  await expect(page.locator("tr:target")).toHaveAttribute("id", "group:family");
});

test.describe("direct links without scripts", () => {
  test.use({ javaScriptEnabled: false });
  test("listed memberships work both ways", async ({ page }) => {
    await page.goto("/accounts");
    await expect(page.locator("#find-resource")).toBeHidden();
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
