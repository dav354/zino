// Contrast checks for the explorer's appearance, shared by demo and guest tests.
const { expect } = require("@playwright/test");

// WCAG relative luminance contrast of two computed colors.
async function contrast(page, foreground, background) {
  return page.evaluate(
    ([fg, bg]) => {
      const rgb = (value) => {
        const probe = document.createElement("i");
        probe.style.color = value;
        document.body.append(probe);
        const computed = getComputedStyle(probe).color;
        probe.remove();
        // color-mix() computes to color(srgb …) with fractions instead of rgb().
        const scale = computed.startsWith("color(srgb") ? 255 : 1;
        return computed
          .match(/[\d.]+/g)
          .slice(0, 3)
          .map((part) => Number(part) * scale);
      };
      const lum = (c) =>
        c
          .map((v) => v / 255)
          .map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
          .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
      const [a, b] = [lum(rgb(fg)), lum(rgb(bg))].sort((x, y) => y - x);
      return (a + 0.05) / (b + 0.05);
    },
    [foreground, background],
  );
}

async function roles(page) {
  return page.evaluate(() => {
    const style = getComputedStyle(document.documentElement);
    return Object.fromEntries(
      [
        "surface",
        "text",
        "muted",
        "accent",
        "focus",
        "success",
        "warning",
        "error",
        "raised",
        "sunken",
        "hover",
        "selected",
      ].map((r) => [r, style.getPropertyValue(`--${r}`).trim()]),
    );
  });
}

async function expectReadable(page, label) {
  const r = await roles(page);
  for (const role of [
    "text",
    "muted",
    "accent",
    "success",
    "warning",
    "error",
  ]) {
    expect(
      await contrast(page, r[role], r.surface),
      `${label} ${role}`,
    ).toBeGreaterThanOrEqual(4.5);
  }
  for (const [role, surface] of [
    ["text", "raised"],
    ["muted", "raised"],
    ["accent", "raised"],
    ["muted", "sunken"],
    ["warning", "sunken"],
    ["error", "sunken"],
    ["text", "hover"],
    ["muted", "hover"],
    ["text", "selected"],
    // Button text on the primary and the irreversible action.
    ["surface", "accent"],
    ["surface", "error"],
  ]) {
    expect(
      await contrast(page, r[role], r[surface]),
      `${label} ${role} on ${surface}`,
    ).toBeGreaterThanOrEqual(4.5);
  }
  expect(
    await contrast(page, r.focus, r.surface),
    `${label} focus`,
  ).toBeGreaterThanOrEqual(3);
}

const background = (page) =>
  page.evaluate(() => getComputedStyle(document.body).backgroundColor);

module.exports = { background, contrast, expectReadable, roles };
