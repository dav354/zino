// Changes to the ZFS module, on the invented NAS. Their tasks stay in the panel, so this file runs
// after panel.spec.js.
const { test, expect } = require("@playwright/test");

const cell = (page, name) => page.locator(`#value-${name}`);
const edit = (page, name) => page.locator(`#value-${name}-edit`);
const field = (page, name) => page.locator(`#value-${name}-field`);
const draft = (page) =>
  page.getByRole("group", { name: "Draft of parameters" });

/** With the keyboard alone, from the value and back to it. */
async function enter(page, name, value) {
  await edit(page, name).press("Enter");
  await expect(field(page, name)).toBeFocused();
  await page.keyboard.type(value);
  await page.keyboard.press("Enter");
}

async function review(page) {
  await draft(page).getByRole("button", { name: "Review" }).click();
  return page.getByRole("dialog");
}

async function apply(page) {
  const dialog = await review(page);
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: change parameters");
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(draft(page)).toHaveCount(0);
}

test("two values change by keyboard, one leaves the draft, and the other is applied", async ({
  page,
}) => {
  const history = "zfs_txg_history";
  const timeout = "zfs_txg_timeout";
  const row = page.locator(
    `[data-section="parameters"] [data-parameter="${history}"]`,
  );
  await page.goto("/host");
  const link = edit(page, history);
  const before = (await cell(page, history).textContent()).trim();
  await enter(page, history, "50");
  await expect(cell(page, history)).toContainText(`${before} → 50`);
  await expect(link).toBeFocused();
  await expect(draft(page)).toContainText("1 change to parameters");
  await enter(page, timeout, "7");
  await expect(cell(page, timeout)).toContainText("5 → 7");
  await expect(draft(page)).toContainText("2 changes to parameters");

  // Both stand in one review.
  const dialog = await review(page);
  await expect(dialog).toContainText("keep it from starting");
  for (const text of [`${history}: 50 instead of`, `${timeout}: 7 instead of`])
    await expect(dialog.locator("ul[data-state]")).toContainText(text);
  await page.keyboard.press("Escape");

  await page
    .getByRole("button", { name: `Take ${timeout} out of the draft` })
    .press("Enter");
  await expect(cell(page, timeout)).toHaveText(/^\s*5\s*$/);
  await expect(edit(page, timeout)).toBeFocused();
  await expect(draft(page)).toContainText("1 change to parameters");
  await apply(page);
  await expect(row).toContainText("zino.conf");
  await expect(cell(page, history)).toHaveText(/^\s*50\s*$/);

  // Leave the NAS as it was for the other tests.
  await enter(page, history, before);
  await apply(page);
  await link.click();
  await cell(page, history).getByRole("button", { name: "Reset" }).click();
  await expect(cell(page, history)).toContainText(`${before} → Reset`);
  await apply(page);
  await expect(row).not.toContainText("zino.conf");
  await expect(cell(page, history)).toHaveText(
    new RegExp(`^\\s*${before}\\s*$`),
  );
});

test("a field goes back, stays or is refused, and nothing moves", async ({
  page,
}) => {
  const name = "zfs_txg_timeout";
  const places = () =>
    page
      .locator("main :is(th, td)")
      .evaluateAll((cells) =>
        cells.map((cell) => JSON.stringify(cell.getBoundingClientRect())),
      );
  await page.goto("/host");
  const link = edit(page, name);
  await link.scrollIntoViewIfNeeded();
  const before = await places();
  await link.press("Enter");
  await expect(field(page, name)).toBeFocused();
  await expect(cell(page, name)).toContainText("A whole number, 0 or more.");
  expect(await places()).toEqual(before);
  await page.keyboard.type("12");
  await page.keyboard.press("Escape");
  await expect(field(page, name)).toHaveCount(0);
  await expect(link).toBeFocused();

  // Unchanged, it closes when the focus leaves it; changed, it waits.
  await link.press("Enter");
  await expect(field(page, name)).toBeFocused();
  const search = page.getByRole("searchbox", { name: "Search", exact: true });
  await search.focus();
  await expect(field(page, name)).toHaveCount(0);
  // A double click on the row opens it too, and inside the field it keeps what was typed.
  const row = page.locator(
    `[data-section="parameters"] [data-parameter="${name}"]`,
  );
  await row.locator("td").nth(5).dblclick();
  await expect(field(page, name)).toBeFocused();
  await field(page, name).fill("many");
  await field(page, name).dblclick();
  await expect(field(page, name)).toHaveValue("many");
  await row.locator("td").first().dblclick();
  await expect(field(page, name)).toHaveValue("many");
  await search.focus();
  await expect(field(page, name)).toHaveValue("many");
  await field(page, name).press("Enter");
  const error = cell(page, name).getByRole("alert");
  await expect(error).toContainText("Enter a whole number");
  await expect(field(page, name)).toHaveValue("many");
  await expect(field(page, name)).toBeFocused();
  await expect(field(page, name)).toHaveAccessibleDescription(/whole number/);
  expect(await places()).toEqual(before);
  await expect(draft(page)).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(error).toHaveCount(0);

  // A word is chosen from a list, and Enter saves it.
  const word = "zfs_vdev_raidz_impl";
  await edit(page, word).press("Enter");
  await expect(field(page, word)).toBeFocused();
  await field(page, word).selectOption("scalar");
  await field(page, word).press("Enter");
  await expect(cell(page, word)).toContainText("→ scalar");
  await draft(page).getByRole("button", { name: "Discard" }).click();
  await expect(draft(page)).toHaveCount(0);
});

test("a star moves a parameter into the block above and keeps the search", async ({
  page,
}) => {
  await page.goto("/host");
  const favorites = page.locator('[data-section="favorites"] tbody tr');
  await expect(favorites).toHaveCount(0);
  const search = page.getByRole("searchbox", { name: "Search" });
  await search.fill("zfs_txg_timeout");
  const star = page.getByRole("button", { name: "Favorite zfs_txg_timeout" });
  await star.click();
  await expect(favorites).toHaveCount(1);
  await expect(favorites).toHaveAttribute("data-parameter", "zfs_txg_timeout");
  await expect(star).toHaveAttribute("aria-pressed", "true");
  await expect(star).toBeFocused();
  await expect(search).toHaveValue("zfs_txg_timeout");
  // The search finds rows of both blocks.
  await search.fill("no such parameter");
  await expect(favorites).toBeHidden();
  await search.fill("");
  await expect(favorites).toBeVisible();
  await star.click();
  await expect(favorites).toHaveCount(0);
});
