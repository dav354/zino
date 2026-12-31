// The sign-in page with providers of identities, on a NAS whose providers do not answer.
const { test, expect } = require("@playwright/test");
const barriers = require("../axe");

const port = Number(process.env.ZINO_NAS_PORT || "18082") + 4000;
test.use({
  baseURL: `http://127.0.0.1:${port}`,
  storageState: { cookies: [], origins: [] },
});

// The name of the machine that runs the test is not part of the look.
const anywhere = (page, heading) =>
  page.evaluate((heading) => {
    document.querySelector(".host").textContent = "nas";
    document.querySelector("h1").textContent = heading;
  }, heading);

for (const scheme of ["light", "dark"]) {
  test(`the page without a password looks as reviewed in ${scheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/login");
    await anywhere(page, "Sign in to nas");
    await barriers(page, "sign-in");
    await expect.soft(page).toHaveScreenshot(`providers-${scheme}.png`);
  });
}

test("a provider that does not answer leaves only what root can do", async ({
  page,
}) => {
  await page.goto("/login");
  await expect(page.locator("input")).toHaveCount(0);
  await page.getByRole("link", { name: "Sign in with Home" }).click();
  await expect(page.getByRole("alert")).toContainText("Home cannot be used");
  await expect(page.locator("main")).toContainText("linux_accounts = true");
  // On a narrow page too.
  await page.setViewportSize({ width: 400, height: 800 });
  const width = () => document.documentElement.scrollWidth;
  expect(await page.evaluate(width)).toBe(400);

  await page.goto("/settings");
  await expect(page).toHaveURL(/\/login$/);
});
