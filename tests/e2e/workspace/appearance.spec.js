// Colours, tables and menus, on the invented NAS.
const { test, expect } = require("@playwright/test");
const { background, contrast, expectReadable, roles } = require("../contrast");

const treeLink = (page, path) => page.locator(`#tree a[href="${path}"]`);
const photosPath = "/datasets/demo-media/photos";

test("system appearance follows the OS until a fixed choice is made", async ({
  page,
}) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/settings");
  const theme = page.getByRole("combobox", { name: "Theme" });
  await expect(theme).toHaveValue("system");
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await page.emulateMedia({ colorScheme: "light" });
  expect(await background(page)).toBe("rgb(255, 255, 255)");
  await theme.selectOption("dark");
  await page.emulateMedia({ colorScheme: "light" });
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await page.getByRole("link", { name: "demo-backup" }).first().click();
  // The address changes before the new page has a body.
  await expect(page.locator("main h1")).toContainText("demo-backup");
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await page.getByRole("link", { name: "Settings" }).click();
  await expect(theme).toHaveValue("dark");
  await page.getByRole("combobox", { name: "Theme" }).selectOption("system");
  expect(await background(page)).toBe("rgb(255, 255, 255)");
});

test("own appearances meet the contrast targets and palettes keep their colors", async ({
  page,
}) => {
  // The dashboard counts what needs attention, and the bar then says it everywhere.
  await page.goto("/");
  await expect(page.locator("#panel-attention a")).toBeVisible();
  await page.goto("/settings");
  const theme = page.getByRole("combobox", { name: "Theme" });
  const values = await theme
    .locator("option")
    .evaluateAll((o) => o.map((x) => x.value));
  expect(values).toHaveLength(17);
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    await expectReadable(page, `system ${scheme}`);
  }
  for (const value of values.slice(1)) {
    await theme.selectOption(value);
    await expect(page.locator("html")).toHaveAttribute("data-theme", value);
    // The page background is exactly the palette's surface.
    const r = await roles(page);
    expect(await contrast(page, r.surface, await background(page))).toBe(1);
    // The bar of the panel puts text on the colors of both states.
    for (const state of ["error", "warning"]) {
      const chip = page.locator("#panel-attention a");
      await chip.evaluate((a, state) => (a.className = state), state);
      const [ground, text] = await chip.evaluate((a) => {
        const style = getComputedStyle(a);
        // Drawn, because the text is a color outside of sRGB notation.
        const pen = document.createElement("canvas").getContext("2d");
        return [style.backgroundColor, style.color].map((color) => {
          pen.fillStyle = color;
          pen.fillRect(0, 0, 1, 1);
          return `rgb(${pen.getImageData(0, 0, 1, 1).data.slice(0, 3)})`;
        });
      });
      expect(
        await contrast(page, text, ground),
        `${value} ${state}`,
      ).toBeGreaterThanOrEqual(4.5);
    }
    if (["light", "dark"].includes(value)) await expectReadable(page, value);
    else
      expect(
        await contrast(page, r.text, r.surface),
        `${value} text`,
      ).toBeGreaterThanOrEqual(4.5);
  }
  // Roles below 4.5:1 stay as their palettes define them (ADR 0021).
  await theme.selectOption("rose-pine-dawn");
  expect((await roles(page)).warning).toBe("#ea9d34");
  await theme.selectOption("one-dark");
  expect((await roles(page)).muted).toBe("#5c6370");
  await treeLink(page, photosPath).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "one-dark");
});

test("tables sort by value and return to the original order", async ({
  page,
}) => {
  await page.goto("/pools/demo-backup");
  const rows = page.locator('table[data-section="topology"] tbody tr');
  const names = () => rows.evaluateAll((r) => r.map((x) => x.dataset.vdev));
  const original = await names();
  expect(original).toEqual(["mirror-0", "sde", "sdf"]);
  const heading = page.getByRole("button", { name: "Device" });
  await heading.focus();
  await heading.press("Enter");
  expect(await names()).toEqual(original);
  await expect(
    page.getByRole("columnheader", { name: "Device" }),
  ).toHaveAttribute("aria-sort", "ascending");
  await heading.click();
  // The disks stay below their mirror.
  expect(await names()).toEqual(["mirror-0", "sdf", "sde"]);
  await heading.click();
  expect(await names()).toEqual(original);
  await page.goto("/");
  await page.getByRole("button", { name: "Free" }).click();
  const pools = page.locator("main tr[data-pool]");
  await expect(pools.first()).toHaveAttribute("data-pool", "demo-media");
  await page.getByRole("button", { name: "Free" }).click();
  await expect(pools.first()).toHaveAttribute("data-pool", "demo-backup");
});

test("the context menu folds the tree by pointer and keyboard", async ({
  page,
}) => {
  await page.goto(photosPath);
  const homes = treeLink(page, "/datasets/demo-media/homes");
  const child = treeLink(page, "/datasets/demo-media/homes/alex");
  const menu = page.getByRole("menu");
  await homes.click({ button: "right" });
  await expect(menu).toBeInViewport({ ratio: 1 });
  await menu.getByRole("menuitem", { name: "Collapse all below" }).click();
  await expect(child).toBeHidden();
  await expect(menu).toBeHidden();
  await page.reload();
  await expect(child).toBeHidden();
  await homes.focus();
  await homes.press("ArrowRight");
  await expect(child).toBeVisible();
  await homes.click({ button: "right" });
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await page.getByRole("link", { name: "Settings" }).click({ button: "right" });
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(homes).toBeHidden();
});

test("keyboard focus and health labels stay readable at 200 percent zoom", async ({
  page,
}) => {
  // Half the CSS viewport of 1280 × 720 matches 200 percent zoom.
  await page.setViewportSize({ width: 640, height: 360 });
  for (const theme of ["light", "dark"]) {
    {
      await page.goto("/settings");
      await page.getByRole("combobox", { name: "Theme" }).selectOption(theme);
      await page.goto("/pools/demo-backup");
      await page.locator("#user-menu summary").focus();
      await page.keyboard.press("Tab");
      const focused = page.locator(":focus");
      await expect(focused).toHaveAccessibleName("Storage");
      await expect(focused).toBeInViewport();
      const outline = await focused.evaluate((e) => {
        const s = getComputedStyle(e);
        return [s.outlineStyle, s.outlineWidth];
      });
      expect(outline).toEqual(["solid", "2px"]);
      for (let i = 0; i < 3; i++) await page.keyboard.press("Tab");
      await expect(page.locator(":focus")).toBeInViewport();
      const faulted = page.locator('tr[data-vdev="sdf"]');
      await faulted.scrollIntoViewIfNeeded();
      await expect(faulted).toContainText("FAULTED");
      await expectReadable(page, theme);
    }
  }
});

for (const mode of ["invalid", "blocked"]) {
  test(`display defaults survive ${mode} storage`, async ({
    page,
    baseURL,
  }) => {
    const external = [];
    page.on("request", (r) => {
      if (!r.url().startsWith(`${baseURL}/`)) external.push(r.url());
    });
    await page.addInitScript((mode) => {
      if (mode === "invalid")
        localStorage.setItem("zino.display", '{"theme":"url(x)"}');
      else
        Object.defineProperty(window, "localStorage", {
          get() {
            throw new DOMException("Blocked", "SecurityError");
          },
        });
    }, mode);
    await page.goto("/settings");
    await expect(page.locator("html")).not.toHaveAttribute("data-theme");
    await page.getByRole("combobox", { name: "Theme" }).selectOption("nord");
    await expect(page.locator("html")).toHaveAttribute("data-theme", "nord");
    if (mode === "invalid") {
      // Another tab starts with the same theme.
      const other = await page.context().newPage();
      await other.goto("/");
      await expect(other.locator("html")).toHaveAttribute("data-theme", "nord");
    }
    expect(external).toEqual([]);
  });
}

test("without scripts the system appearance applies and no choice is offered", async ({
  browser,
}) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    colorScheme: "dark",
  });
  const page = await context.newPage();
  await page.goto("/");
  await expect(page.getByRole("combobox")).toHaveCount(0);
  expect(await background(page)).toBe("rgb(27, 28, 30)");
  await expect(page.locator("main tr[data-pool]")).toHaveCount(2);
  await context.close();
});

// Any refused style or script and any uncaught error fails the test that saw it.

test("the sign-in page starts in an empty name", async ({ browser }) => {
  const context = await browser.newContext({ storageState: undefined });
  const page = await context.newPage();
  await page.goto("/login");
  const name = page.getByLabel("User name");
  await expect(name).toBeFocused();
  await expect(name).toHaveValue("");
  await expect(name).toHaveAttribute("autocomplete", "username");
  await context.close();
});

test("the tab icon is readable in light and dark tabs", async ({
  playwright,
  browserName,
  baseURL,
}) => {
  for (const [scheme, dark] of [
    ["light", true],
    ["dark", false],
  ]) {
    // Images in Firefox follow the system, which an emulated color scheme does not change.
    const browser = await playwright[browserName].launch({
      firefoxUserPrefs: { "ui.systemUsesDarkTheme": dark ? 0 : 1 },
    });
    const page = await browser.newPage({ baseURL, colorScheme: scheme });
    await page.goto("/login");
    const href = await page.locator('link[rel="icon"]').getAttribute("href");
    const brightness = await page.evaluate(async (src) => {
      const image = new Image();
      image.src = `${src}?${Math.random()}`;
      await image.decode();
      const canvas = new OffscreenCanvas(32, 32).getContext("2d");
      canvas.drawImage(image, 0, 0, 32, 32);
      const { data } = canvas.getImageData(0, 0, 32, 32);
      const drawn = [];
      for (let i = 0; i < data.length; i += 4)
        if (data[i + 3] > 250) drawn.push(data[i]);
      return drawn.reduce((sum, v) => sum + v, 0) / drawn.length;
    }, href);
    await browser.close();
    expect(brightness < 128, scheme).toBe(dark);
  }
});

test("times are local, with the exact time at hand", async ({ browser }) => {
  for (const javaScriptEnabled of [true, false]) {
    const context = await browser.newContext({
      javaScriptEnabled,
      timezoneId: "Asia/Tokyo",
    });
    const page = await context.newPage();
    await page.goto(`${photosPath}?tab=snapshots`);
    const time = page.locator('[data-section="snapshots"] time').first();
    await expect(time).toHaveAttribute("datetime", "2026-12-18T00:00:00Z");
    await expect(time).toHaveAttribute("title", "2026-12-18 00:00:00 UTC");
    await expect(time).toHaveText(
      javaScriptEnabled ? /^18 Dec( 2026)? 09:00$/ : "2026-12-18 00:00:00 UTC",
    );
    await context.close();
  }
});
