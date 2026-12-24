// Accessibility rules on the page as it is now.
const { readFileSync } = require("node:fs");
const { expect } = require("@playwright/test");

module.exports = async (page, name) => {
  await page.evaluate(readFileSync(process.env.ZINO_AXE, "utf8"));
  const found = await page.evaluate(async () => {
    const { violations } = await window.axe.run(document, {
      runOnly: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"],
    });
    return violations.map((v) => [v.id, v.nodes.map((n) => n.html)]);
  });
  expect.soft(found, name).toEqual([]);
};
