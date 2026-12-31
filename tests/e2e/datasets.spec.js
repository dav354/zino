// Dataset changes inside the helper's subtree, checked against root's readings.
const { test, expect } = require("@playwright/test");
const { previewSnapshot, signIn, step, utc } = require("./guest");

async function previewProperty(page, dataset, property, value) {
  await page.goto(`/datasets/${dataset}`);
  await page.locator(`#edit-${property}`).click();
  const way = value === undefined ? "inherit" : "set";
  await page.locator(`[name="action"][value="${way}"]`).check();
  const field = page.locator('[name="value"]');
  if (["quota", "recordsize"].includes(property)) await field.fill(value);
  else if (value !== undefined) await field.selectOption(value);
  await page.getByRole("button", { name: "Preview change" }).click();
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
  await expect(page.locator('main [href^="/changes/"]')).toHaveCount(0);
  const sibling = await page.request.post("/changes/snapshot", {
    form: { dataset: "tank/media-old", name: "forged" },
  });
  expect(sibling.status()).toBe(503);
  expect(await sibling.text()).toContain("only in tank/media");

  const effect = page.locator("ul[data-state] li");
  await page.goto("/datasets/tank/media/photos");
  await expect(access).toHaveAttribute("data-access", "true");
  await previewSnapshot(page, "tank/media/photos", "single", false);
  await expect(effect).toHaveText(["tank/media/photos@single"]);
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs snapshot -- tank/media/photos@single",
  );
  await applySnapshots(page, "snapshot tank/media/photos@single", [
    "tank/media/photos@single",
  ]);

  await previewSnapshot(page, "tank/media", "taken", true);
  await expect(page.getByRole("alert")).toContainText(
    "Already exists: tank/media/photos@taken",
  );
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);
  await previewSnapshot(page, "tank/media", "browser", true);
  const tree = ["tank/media@browser", "tank/media/photos@browser"];
  await expect(effect).toHaveText(tree);
  await applySnapshots(
    page,
    "snapshot tank/media@browser and descendants",
    tree,
  );
  await page.goto("/datasets/tank/media/photos?tab=snapshots");
  await expect(
    page.locator('table[data-section="snapshots"] tbody a'),
  ).toHaveText(["@browser", "@single", "@taken"]);

  await previewProperty(page, "tank/media", "compression");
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

  // Debian has OpenZFS 2.3.9, before default quotas.
  const quotas = process.env.ZINO_SYSTEM === "debian" ? 0 : 1;
  await page.goto("/datasets/tank/media");
  await expect(page.locator("#edit-quota")).toHaveCount(1);
  await expect(page.locator("#edit-defaultuserquota")).toHaveCount(quotas);
  await previewProperty(page, "tank/media", "quota", "none");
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
  await previewProperty(page, "tank/media/photos", "atime", "off");
  step("ssh-atime");
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.getByRole("alert")).toContainText(
    "changed after the preview",
  );
  await expect(page.locator("h1")).not.toContainText("Done");
  await previewProperty(page, "tank/media/photos", "atime", "off");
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

  await previewProperty(page, "tank/media/photos", "sync", "disabled");
  await expect(page.getByRole("note")).toContainText(
    "can lose the last seconds of writes",
  );
  expect(
    await applyProperty(
      page,
      "set sync=disabled on tank/media/photos",
      "tank/media/photos",
      "sync",
    ),
  ).toEqual({ value: "disabled", source: { type: "LOCAL", data: "-" } });

  await createAndReset(page, browser);
  await page.goto("/snapshots/tank/media@browser");
  await page.locator("#clone summary").click();
  const clone = page.locator('[data-form="clone"]');
  await clone.getByLabel("Full clone name").fill("tank/media/check");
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
  await expect(page.locator('main [href^="/changes/"]')).toHaveCount(0);
  await page.close();
});

async function previewChild(page, preset, name) {
  await page.goto(`/changes/create?dataset=tank/media&preset=${preset}`);
  await page.locator('[name="name"]').fill(name);
  await page.getByRole("button", { name: "Preview creation" }).click();
}

// The same workflow in the dialog, started from the toolbar.
async function previewVolume(page, name, size) {
  await page.getByRole("link", { name: "Create dataset" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.locator('[name="name"]').fill(name);
  await dialog.getByRole("button", { name: "VM volume" }).click();
  await dialog.locator('[name="size"]').fill(size);
  await expect(dialog.locator('[name="name"]')).toHaveValue(name);
  await dialog.getByRole("button", { name: "Preview creation" }).click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    `/usr/sbin/zfs create -V ${size} -b 16384 -- tank/media/${name}`,
  );
  return dialog;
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
  // Large records, up to what the module of this host allows.
  await previewProperty(page, "tank/media/films", "recordsize", "8388608");
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zfs set -- recordsize=8388608 tank/media/films",
  );
  expect(
    await applyProperty(
      page,
      "set recordsize=8M on tank/media/films",
      "tank/media/films",
      "recordsize",
    ),
  ).toMatchObject({ value: "8388608", source: { type: "LOCAL" } });
  await previewChild(page, "general", "films");
  await expect(page.getByRole("alert")).toContainText("Already exists");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);

  await page.goto("/changes/property?dataset=tank/media&property=atime");
  await page.locator('[name="action"][value="reset"]').check();
  await page.getByRole("button", { name: "Preview change" }).click();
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
  await live.goto("/datasets/tank/media");
  let dialog = await previewVolume(live, "vm-disk", "16777216");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText(
    "Done: create volume tank/media/vm-disk",
  );
  const volume =
    step("observe").settable.datasets["tank/media/vm-disk"].properties;
  expect(volume.volsize.value).toBe("16777216");
  expect(volume.volblocksize.value).toBe("16384");
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(
    live.locator("main").getByRole("link", { name: "vm-disk" }),
  ).toBeVisible();
  await expect(
    live.getByRole("link", { name: "Create dataset" }),
  ).toBeFocused();

  dialog = await previewVolume(live, "too-large", "8589934592");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("alert")).toContainText(
    "zfs reported a failure",
  );
  await live.keyboard.press("Escape");

  // The session ends between review and Apply.
  dialog = await previewVolume(live, "signed-out", "16777216");
  await live.context().clearCookies();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.getByRole("alert")).toContainText(
    "Your session has ended. Nothing was planned and nothing ran.",
  );
  await expect(live.locator('input[type="password"]')).toHaveCount(0);
  const { datasets } = step("observe").datasets;
  expect(datasets).not.toHaveProperty("tank/media/too-large");
  expect(datasets).not.toHaveProperty("tank/media/signed-out");
  await dialog.getByRole("link", { name: "Sign in" }).click();
  await expect(live).toHaveURL(/\/login$/);
  await live.close();
}
