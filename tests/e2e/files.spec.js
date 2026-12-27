// Apply a record size and a compression to files that already exist.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const name = "tank/media/library";

function state(reading, dataset = name) {
  const settable = reading.settable.datasets[dataset].properties;
  const { mounted, mountpoint } = reading.datasets.datasets[dataset].properties;
  return [settable.recordsize.value, mounted.value, mountpoint.value];
}

test("existing files are copied, compared, swapped and rewritten", async ({
  page,
}) => {
  test.setTimeout(300_000);
  await signIn(page);
  const dialog = page.getByRole("dialog");
  const heading = dialog.locator("h1");
  const task = (text) =>
    page.locator("[data-task]").filter({ hasText: text }).first();
  const status = (text) => task(text).locator('[data-field="state"]');
  const include = async (property, value) => {
    await page.goto(`/datasets/${name}`);
    await page.locator(`#edit-${property}`).click();
    const field = dialog.locator('[name="value"]');
    if (property === "recordsize") await field.fill(value);
    else await field.selectOption(value);
    await dialog.locator('[name="existing"]').check();
    await dialog.getByRole("button", { name: "Preview change" }).click();
    await expect(heading).toContainText("Review:");
    await dialog.getByRole("button", { name: "Apply" }).click();
    await expect(heading).toContainText("Started:");
    await dialog.getByRole("link", { name: "Close" }).click();
  };
  const discard = async () => {
    await page.goto(`/datasets/${name}-new`);
    await page.locator("#more-actions summary").click();
    await page.getByRole("button", { name: "Destroy" }).click();
    await dialog.locator('[name="confirm"]').fill(`${name}-new`);
    await dialog.getByRole("button", { name: "Apply" }).click();
    await expect(heading).toContainText("Done:");
  };
  const mountpoint = "/mnt/media/library";
  const original = ["131072", "yes", mountpoint];
  const copying = "Change the record size of";

  // A program that writes keeps the original as it is.
  step("write");
  await include("recordsize", "1M");
  await expect(status(copying)).toHaveText("failed", { timeout: 30_000 });
  await expect(task(copying)).toContainText("open for writing");
  expect(state(step("read"))).toEqual(original);

  // A program that reads delays the swap, and the operator stops it.
  await include("recordsize", "1M");
  const running = page.locator('[data-task][data-state="running"]');
  await expect(running).toContainText("Waiting", { timeout: 60_000 });
  await page.locator(".job").getByRole("button", { name: "Stop" }).click();
  await expect(status(copying)).toHaveText("cancelled", { timeout: 30_000 });
  expect(state(step("check"))).toEqual(original);
  await discard();

  // A rollback meanwhile is allowed, and an older copy never replaces its result.
  await include("recordsize", "1M");
  await expect(running).toContainText("Waiting", { timeout: 60_000 });
  step("rollback");
  await expect(status(copying)).toHaveText("failed", { timeout: 30_000 });
  expect(state(step("check"))).toEqual(original);
  await discard();

  // The verified copy must also stay read-only while the original is busy.
  await include("recordsize", "1M");
  await expect(running).toContainText("Waiting", { timeout: 60_000 });
  step("unprotect-copy");
  await expect(status(copying)).toHaveText("failed", { timeout: 30_000 });
  expect(state(step("check"))).toEqual(original);
  await discard();

  // The swap goes on once the reader has left.
  await include("recordsize", "1M");
  await expect(running).toContainText("Waiting", { timeout: 60_000 });
  step("leave");
  await expect(status(copying)).toHaveText("completed", { timeout: 30_000 });
  const swapped = step("observe");
  expect(state(swapped)).toEqual(["1048576", "yes", mountpoint]);
  expect(state(swapped, `${name}-old`).slice(0, 2)).toEqual(["131072", "no"]);

  await include("compression", "zstd");
  const rewriting = "Rewrite the files";
  await expect(status(rewriting)).toHaveText("completed", { timeout: 60_000 });
  expect(state(step("smaller"))).toEqual(["1048576", "yes", mountpoint]);
});
