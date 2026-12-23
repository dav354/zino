// Dataset changes inside the helper's subtree, checked against root's readings.
const { test, expect } = require("@playwright/test");
const { previewSnapshot, signIn, step, utc } = require("./guest");

async function previewProperty(page, property, value) {
  const form = page.locator('[data-form="property"]');
  await form.locator("select").selectOption(property);
  if (value === undefined) {
    await form.getByRole("button", { name: "Preview inherit" }).click();
  } else {
    await form.locator('input[name="value"]').fill(value);
    await form.getByRole("button", { name: "Preview set" }).click();
  }
}

// Apply, then check every created snapshot against root's reading.
async function applySnapshots(page, label, names) {
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText(`Done: ${label}`);
  const root = step("observe");
  await expect(page.locator("ul[data-state] li")).toHaveText(
    names.map(
      (name) =>
        `${name}, created ${utc(root.snapshots.datasets[name].properties.creation.value)}`,
    ),
  );
  return root;
}

async function applyProperty(page, label, dataset, property) {
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText(`Done: ${label}`);
  return step("observe").settable.datasets[dataset].properties[property];
}

test("dataset changes stay inside the helper's subtree and match root", async ({
  browser,
}) => {
  test.setTimeout(240000);
  const { cli } = step("plan");
  expect(cli.unchanged).toBe(true);
  expect(cli["plan-scrub"]).toMatchObject({ exit: 0, err: "" });
  expect(cli["plan-scrub"].out).toContain("/usr/sbin/zpool scrub -- tank");
  expect(cli["plan-inherit"].exit).toBe(0);
  expect(cli["plan-taken"].exit).toBe(3);
  expect(cli["plan-taken"].err).toContain(
    "Already exists: tank/media/photos@taken",
  );
  expect(cli["plan-root"].exit).toBe(1);
  expect(cli["plan-root"].err).toContain("refusing to run as root");
  expect(cli["plan-root"].out).toBe("");
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  const access = page.locator("[data-access]");
  await page.goto("/datasets/tank");
  await expect(access).toContainText(
    "allows changes only in tank/media and its descendants",
  );
  await expect(page.locator("[data-form]")).toHaveCount(0);
  const sibling = await page.request.post("/changes/snapshot", {
    form: { dataset: "tank/media-old", name: "forged" },
  });
  expect(sibling.status()).toBe(503);
  expect(await sibling.text()).toContain("only in tank/media");

  const effect = page.locator("ul[data-state] li");
  await page.goto("/datasets/tank/media/photos");
  await expect(access).toHaveAttribute("data-access", "true");
  await previewSnapshot(page, "single", false);
  await expect(effect).toHaveText(["tank/media/photos@single"]);
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs snapshot -- tank/media/photos@single",
  );
  await applySnapshots(page, "snapshot tank/media/photos@single", [
    "tank/media/photos@single",
  ]);

  await page.goto("/datasets/tank/media");
  await previewSnapshot(page, "taken", true);
  await expect(page.getByRole("alert")).toContainText(
    "Already exists: tank/media/photos@taken",
  );
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);
  await page.goto("/datasets/tank/media");
  await previewSnapshot(page, "browser", true);
  const tree = ["tank/media@browser", "tank/media/photos@browser"];
  await expect(effect).toHaveText(tree);
  await applySnapshots(
    page,
    "snapshot tank/media@browser and descendants",
    tree,
  );
  await page.goto("/datasets/tank/media/photos");
  await expect(
    page.locator('table[data-section="snapshots"] tbody tr td:first-child'),
  ).toHaveText([
    "tank/media/photos@browser",
    "tank/media/photos@single",
    "tank/media/photos@taken",
  ]);

  await page.goto("/datasets/tank/media");
  await previewProperty(page, "compression");
  await expect(effect.first()).toHaveText(
    "tank/media: zstd (Local) → lz4 (Inherited from tank)",
  );
  // The terminal previewed the same change before the browser.
  for (const line of await effect.allTextContents())
    expect(cli["plan-inherit"].out).toContain(`  ${line}\n`);
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs inherit -- compression tank/media",
  );
  expect(
    await applyProperty(
      page,
      "inherit compression on tank/media",
      "tank/media",
      "compression",
    ),
  ).toEqual({ value: "lz4", source: { type: "INHERITED", data: "tank" } });

  await page.goto("/datasets/tank/media");
  await previewProperty(page, "quota", "none");
  await expect(effect.first()).toContainText("→ none (Local)");
  await expect(page.locator("main")).toContainText(
    "reports a local value of 0",
  );
  expect(
    await applyProperty(
      page,
      "set quota=none on tank/media",
      "tank/media",
      "quota",
    ),
  ).toEqual({ value: "0", source: { type: "LOCAL", data: "-" } });

  // A source-only change over SSH stops the plan; a fresh review then works.
  await page.goto("/datasets/tank/media/photos");
  await previewProperty(page, "atime", "off");
  step("ssh-atime");
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.getByRole("alert")).toContainText(
    "changed after the preview",
  );
  await expect(page.locator("h1")).not.toContainText("Done");
  await page.goto("/datasets/tank/media/photos");
  await previewProperty(page, "atime", "off");
  await expect(effect.first()).toHaveText(
    "tank/media/photos: on (Inherited from tank) → off (Local)",
  );
  expect(
    await applyProperty(
      page,
      "set atime=off on tank/media/photos",
      "tank/media/photos",
      "atime",
    ),
  ).toEqual({ value: "off", source: { type: "LOCAL", data: "-" } });

  await createAndReset(page, browser);
  await page.goto("/datasets/tank/media");
  const clone = page.locator('[data-form="clone"]');
  await clone.getByLabel("Source snapshot").selectOption("tank/media@browser");
  await clone.getByLabel("Full clone target").fill("tank/media/check");
  await clone.getByRole("button", { name: "Preview clone" }).click();
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs clone -- tank/media@browser tank/media/check",
  );
  await expect(page.locator("ul[data-state]")).toContainText(
    "Origin: tank/media@browser",
  );
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText(
    "Done: clone tank/media@browser to tank/media/check",
  );
  expect(
    step("observe").properties.datasets["tank/media/check"].properties.origin
      .value,
  ).toBe("tank/media@browser");
  await page.goto("/datasets/tank/media/check");
  await expect(page.locator("main")).toContainText("tank/media@browser");

  // A rename does not carry the grant, and a new dataset does not inherit it.
  step("replace-root");
  await page.goto("/datasets/tank/media");
  await expect(access).toContainText("renamed, replaced or removed");
  await expect(page.locator("[data-form]")).toHaveCount(0);
  await page.close();
});

async function previewChild(page, preset, name, size) {
  await page.goto("/datasets/tank/media");
  const form = page.locator(`[data-preset="${preset}"]`);
  await form.locator(":scope > summary").click();
  await form.locator('[name="name"]').fill(name);
  if (size) await form.locator('[name="size"]').fill(size);
  await form.getByRole("button", { name: "Preview creation" }).click();
}

async function createAndReset(page, browser) {
  await previewChild(page, "media", "films");
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs create -o atime=off -o recordsize=1048576 -- tank/media/films",
  );
  const preview = page.locator("ul[data-state]");
  await expect(preview).toContainText("compression=lz4 (Inherited from tank)");
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText(
    "Done: create filesystem tank/media/films",
  );
  const films =
    step("observe").settable.datasets["tank/media/films"].properties;
  expect(films.atime).toMatchObject({
    value: "off",
    source: { type: "LOCAL" },
  });
  expect(films.recordsize).toMatchObject({
    value: "1048576",
    source: { type: "LOCAL" },
  });
  expect(films.compression.source.type).toBe("INHERITED");
  await previewChild(page, "general", "films");
  await expect(page.getByRole("alert")).toContainText("Already exists");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);

  await page.goto("/datasets/tank/media");
  const property = page.locator('[data-form="property"]');
  await property.locator("select").selectOption("atime");
  await property
    .getByRole("button", { name: "Preview reset including descendants" })
    .click();
  for (const child of ["photos", "films"]) {
    await expect(preview).toContainText(
      `tank/media/${child}: off (Local) → on (Inherited from tank)`,
    );
  }
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText(
    "Done: reset atime on tank/media and descendants",
  );
  const reset = step("observe").settable.datasets;
  for (const child of ["photos", "films"]) {
    expect(reset[`tank/media/${child}`].properties.atime).toEqual({
      value: "on",
      source: { type: "INHERITED", data: "tank" },
    });
  }

  const live = await browser.newPage();
  await signIn(live);
  await previewChild(live, "vm", "vm-disk", "16777216");
  await expect(live.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs create -V 16777216 -b 16384 -- tank/media/vm-disk",
  );
  await live.getByRole("button", { name: "Apply" }).click();
  await expect(live.locator("h1")).toHaveText(
    "Done: create volume tank/media/vm-disk",
  );
  const volume =
    step("observe").settable.datasets["tank/media/vm-disk"].properties;
  expect(volume.volsize.value).toBe("16777216");
  expect(volume.volblocksize.value).toBe("16384");
  await previewChild(live, "vm", "too-large", "8589934592");
  await live.getByRole("button", { name: "Apply" }).click();
  await expect(live.getByRole("alert")).toContainText("zfs reported a failure");
  expect(step("observe").datasets.datasets).not.toHaveProperty(
    "tank/media/too-large",
  );
  await live.close();
}
