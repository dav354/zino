// Encryption with passphrases and a key file, with and without scripts.
const { readFileSync } = require("node:fs");
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

async function previewKey(page, name, action) {
  await page.goto(`/datasets/${name}`);
  if (action !== "load") await page.locator("#more-actions summary").click();
  const label = `${action[0].toUpperCase()}${action.slice(1)} key`;
  await page.getByRole("button", { name: label }).click();
}

async function apply(page, passphrase, repeat) {
  if (passphrase)
    await page.getByLabel("Passphrase", { exact: true }).fill(passphrase);
  if (repeat)
    await page.getByLabel("Repeat passphrase", { exact: true }).fill(repeat);
  await page.getByRole("button", { name: "Apply" }).click();
  const body = await page.content();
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

test("passphrases and key files unlock, change and stay out of the page", async ({
  browser,
}) => {
  test.setTimeout(240000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  const scripted = await browser.newPage();
  await signIn(scripted);
  const [original, changed] = readFileSync(process.env.ZINO_KEY_INPUT, "utf8")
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
  await page.getByRole("link", { name: "Create dataset" }).click();
  const general = page.locator('[data-form="create"]');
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
  expect(state(step("busy"), name)).toEqual(loaded);

  await previewKey(page, name, "unload");
  await apply(page);
  await expect(page.getByRole("alert")).toContainText(
    "key and mount state did not change",
  );
  await expect(page.locator("main [data-native]")).toContainText(
    /^cannot unmount /,
  );
  expect(state(step("unbusy"), name)).toEqual(loaded);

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
  await expect(page.locator("main [data-native]")).toHaveCount(0);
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
  await expect(page.locator("main [data-native]")).toHaveCount(0);
  expect(state(step("observe"), name)).toEqual(locked);
  await previewKey(page, name, "load");
  await apply(page, changed);
  await expect(page.locator("h1")).toHaveText(`Done: load key on ${name}`);

  // One key for several filesystems, one of them mounted inside another.
  const [inner, clone, late] = [
    `${name}/inner`,
    "tank/media/clone",
    `${name}/late`,
  ];
  const family = step("family");
  expect(state(family, clone).root).toBe(name);
  await previewKey(page, name, "unload");
  await expect(page.getByRole("alert")).toContainText(
    `in this order: zfs unmount ${clone}, zfs unmount ${inner}.`,
  );
  step("unmount-family");
  await previewKey(page, name, "unload");
  await apply(page);
  await expect(page.locator("h1")).toHaveText(`Done: unload key on ${name}`);
  await previewKey(page, name, "load");
  await expect(page.locator("[data-command]")).toHaveText(
    new RegExp(`mount -- ${name}\\n.*mount -- ${inner}\\n.*mount -- ${clone}$`),
  );
  await expect(page.locator("ul[data-state]")).toContainText(
    `${late}: stays unmounted, because canmount is noauto`,
  );
  await apply(page, changed);
  await expect(page.locator("h1")).toHaveText(`Done: load key on ${name}`);
  const open = step("observe");
  for (const each of [name, inner, clone])
    expect(state(open, each).mounted).toBe("yes");
  expect(state(open, clone).key).toBe("available");
  expect(state(open, late)).toEqual({
    ...state(family, late),
    key: "available",
    mounted: "no",
  });
  step("family-gone");

  const file = "tank/media/key-file";
  const fileState = {
    ...loaded,
    root: file,
    location: "file:///run/zino-keys/passphrase",
  };
  expect(state(step("file-setup"), file)).toEqual({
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
  expect(state(step("file-mode"), file)).toEqual({
    ...fileState,
    key: "unavailable",
    mounted: "no",
  });
  await previewKey(scripted, file, "load");
  await expect(scripted.getByRole("dialog")).toContainText(
    "Only the configured local key file",
  );
  await apply(scripted);
  await expect(scripted.locator("dialog h1")).toHaveText(
    `Done: load key on ${file}`,
  );
  await previewKey(scripted, file, "change");
  await expect(scripted.getByRole("alert")).toContainText(
    "loads its key from a file",
  );
  await expect(scripted.getByRole("button", { name: "Apply" })).toHaveCount(0);
  const root = step("observe");
  expect(state(root, file)).toEqual(fileState);
  expect(state(root, name)).toEqual(loaded);

  step("share-key");
  await previewKey(scripted, file, "unload");
  await expect(scripted.getByRole("alert")).toContainText(
    "shared by a dataset outside the helper's grant",
  );
  await expect(scripted.getByRole("button", { name: "Apply" })).toHaveCount(0);

  step("no-mount");
  await previewKey(page, name, "unload");
  await apply(page);
  await expect(page.locator("h1")).toHaveText(`Done: unload key on ${name}`);
  await previewKey(page, name, "load");
  await expect(page.locator("ul[data-state]")).toContainText("no mount");
  await apply(page, changed);
  await expect(page.locator("h1")).toHaveText(`Done: load key on ${name}`);
  const unmounted = { ...loaded, mounted: "no" };
  expect(state(step("observe"), name)).toEqual(unmounted);
  expect(state(step("hold-load"), name)).toEqual(locked);

  // The key loads, but the mount would follow under a grant that is gone.
  await previewKey(page, name, "load");
  await page.getByLabel("Passphrase", { exact: true }).fill(changed);
  const answered = page.waitForResponse("**/changes/apply");
  await page.getByRole("button", { name: "Apply" }).click({
    noWaitAfter: true,
  });
  expect(state(step("replace-grant"), name)).toEqual(unmounted);
  await answered;
  await expect(page.locator("[data-reason]")).toHaveAttribute(
    "data-reason",
    "key_partly_applied",
  );
  expect(state(step("observe"), name)).toEqual(unmounted);
  await scripted.close();
  await page.close();
});
