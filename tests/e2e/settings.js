// The settings of Zino, chosen on their page.
const { expect } = require("@playwright/test");

const attribute = { Theme: "data-theme", "Text size": "data-text-size" };

/** Choose on the open settings page and wait for the page that has it. */
async function choose(page, label, value) {
  await page.getByRole("combobox", { name: label }).selectOption(value);
  await expect(page.locator("html")).toHaveAttribute(attribute[label], value);
  await page.waitForLoadState();
}

/** Take every choice of this person away. */
async function reset(page) {
  await page.goto("/settings");
  const buttons = page.getByRole("button", { name: /^Reset / });
  for (let left = await buttons.count(); left > 0; left--) {
    await buttons.first().click();
    await expect(buttons).toHaveCount(left - 1);
  }
}

module.exports = { choose, reset };
