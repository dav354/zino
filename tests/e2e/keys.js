const { readFileSync } = require("node:fs");
const { expect } = require("@playwright/test");

async function previewKey(page, name, action) {
  await page.goto(`/datasets/${name}`);
  await page
    .locator('[data-form="key"]')
    .getByRole("button", { name: `Preview ${action} key` })
    .click();
}

async function apply(page, passphrase, repeat) {
  if (passphrase)
    await page.getByLabel("Passphrase", { exact: true }).fill(passphrase);
  if (repeat)
    await page.getByLabel("Repeat passphrase", { exact: true }).fill(repeat);
  await page.getByRole("button", { name: "Apply" }).click();
  const body = await page.locator("main").innerHTML();
  expect(
    [passphrase, repeat].some((secret) => secret && body.includes(secret)),
  ).toBe(false);
}

function state(reading, name) {
  const props = reading.properties.datasets[name].properties;
  return {
    root: props.encryptionroot.value,
    format: props.keyformat.value,
    location: props.keylocation.value,
    key: props.keystatus.value,
    mounted: reading.datasets.datasets[name].properties.mounted.value,
  };
}

async function encryption(page, scripted, step) {
  const [original, changed] = readFileSync(process.env.ZFSUI_KEY_INPUT, "utf8")
    .trim()
    .split("\n");
  const name = "tank/media/private";
  const loaded = {
    root: name,
    format: "passphrase",
    location: "prompt",
    key: "available",
    mounted: "yes",
  };
  const locked = { ...loaded, key: "unavailable", mounted: "no" };
  await page.goto("/datasets/tank/media");
  const general = page.locator('[data-preset="general"]');
  await general.locator(":scope > summary").click();
  await general.locator('[name="name"]').fill("private");
  await general.getByLabel("Encrypt with a new passphrase").check();
  await expect(page.locator('input[type="password"]')).toHaveCount(0);
  await general.getByRole("button", { name: "Preview creation" }).click();
  await expect(page.locator("[data-command]")).toContainText(
    "keylocation=prompt",
  );
  await apply(page, original, original);
  await expect(page.locator("h1")).toHaveText(
    `Done: create encrypted filesystem ${name}`,
  );
  expect(state(step("key-busy"), name)).toEqual(loaded);

  await previewKey(page, name, "unload");
  await apply(page);
  await expect(page.getByRole("alert")).toContainText(
    "key and mount state did not change",
  );
  expect(state(step("key-unbusy"), name)).toEqual(loaded);

  await previewKey(page, name, "unload");
  await expect(page.locator("[data-command]")).toContainText(
    `unmount -- ${name}`,
  );
  await apply(page);
  await expect(page.locator("h1")).toHaveText(`Done: unload key on ${name}`);
  expect(state(step("observe"), name)).toEqual(locked);

  await previewKey(page, name, "load");
  await expect(page.locator('input[type="password"]')).toHaveCount(1);
  await apply(page, changed);
  await expect(page.getByRole("alert")).toContainText(
    "key and mount state did not change",
  );
  expect(state(step("observe"), name)).toEqual(locked);

  await previewKey(page, name, "load");
  await expect(page.locator("[data-command]")).toContainText(
    `mount -- ${name}`,
  );
  await apply(page, original);
  await expect(page.locator("h1")).toHaveText(`Done: load key on ${name}`);
  expect(state(step("observe"), name)).toEqual(loaded);

  await previewKey(page, name, "change");
  await expect(page.locator('input[type="password"]')).toHaveCount(2);
  await apply(page, changed, changed);
  await expect(page.locator("h1")).toHaveText(`Done: change key on ${name}`);
  expect(state(step("observe"), name)).toEqual(loaded);
  await previewKey(page, name, "unload");
  await apply(page);
  await expect(page.locator("h1")).toHaveText(`Done: unload key on ${name}`);
  expect(state(step("observe"), name)).toEqual(locked);
  await previewKey(page, name, "load");
  await apply(page, original);
  await expect(page.getByRole("alert")).toContainText(
    "key and mount state did not change",
  );
  expect(state(step("observe"), name)).toEqual(locked);
  await previewKey(page, name, "load");
  await apply(page, changed);
  await expect(page.locator("h1")).toHaveText(`Done: load key on ${name}`);

  const file = "tank/media/key-file";
  const fileState = {
    ...loaded,
    root: file,
    location: "file:///run/zfsui-keys/passphrase",
  };
  expect(state(step("key-file-setup"), file)).toEqual({
    ...fileState,
    key: "unavailable",
    mounted: "no",
  });
  await previewKey(scripted, file, "load");
  await expect(scripted.locator('input[type="password"]')).toHaveCount(0);
  await apply(scripted);
  await expect(scripted.getByRole("alert")).toContainText(
    "root-owned regular file",
  );
  expect(state(step("key-file-mode"), file)).toEqual({
    ...fileState,
    key: "unavailable",
    mounted: "no",
  });
  await previewKey(scripted, file, "load");
  await expect(scripted.locator("main")).toContainText(
    "Only the configured local key file",
  );
  await apply(scripted);
  await expect(scripted.locator("h1")).toHaveText(`Done: load key on ${file}`);
  await previewKey(scripted, file, "change");
  await expect(scripted.getByRole("alert")).toContainText(
    "loads its key from a file",
  );
  await expect(scripted.getByRole("button", { name: "Apply" })).toHaveCount(0);
  const root = step("observe");
  expect(state(root, file)).toEqual(fileState);
  expect(state(root, name)).toEqual(loaded);
}

module.exports = { encryption };
