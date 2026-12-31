// NFS exports from the form to a client, and what happens past Zino.
const { test, expect } = require("@playwright/test");
const {
  applyToExisting,
  shareBetween,
  signIn,
  step,
  takeOver,
} = require("./guest");

const photos = "tank/media/photos";
const locked = "tank/media/locked";
const native = "tank/media/native";
const client = "10.99.0.2";
const options = "sync,root_squash,sec=sys,no_subtree_check,mountpoint";
const button = (page, name) => page.getByRole("button", { name });
// The settings of the server have a draft of their own.
const reviewShares = (page) =>
  button(page.getByRole("group", { name: "Draft of shares" }), "Review");
const heading = (page) => page.locator("h1");
const difference = (page) => page.locator("[data-difference]");

async function save(page, dataset, access, options = {}) {
  await page.goto(`/shares/export?dataset=${dataset}`);
  for (const [name, on] of Object.entries(options))
    await page.locator(`[name="${name}"]`).selectOption(on ? "on" : "off");
  for (const [name, clients] of Object.entries(access))
    await page.locator(`[name="${name}"]`).fill(clients);
  await button(page, "Save in the draft").click();
  await expect(heading(page)).toHaveText("Saved in the draft");
}

async function review(page) {
  await page.goto("/shares");
  await reviewShares(page).click();
  await expect(difference(page)).toBeVisible();
}

async function apply(page) {
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText("Done: change NFS exports");
}

// Name the step that hangs before the whole test ends.
test.use({ actionTimeout: 30_000 });

test("a client sees exactly the reviewed exports", async ({ browser }) => {
  test.setTimeout(300000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  await page.goto(`/datasets/${photos}?tab=sharing`);
  await expect(page.locator("main")).toContainText(
    "This dataset is not shared.",
  );
  let seen = step("client").cli;
  expect([seen.photos.mount === 0, seen.locked.mount === 0]).toEqual([
    false,
    false,
  ]);

  // The first export also creates the directory for it.
  await save(page, photos, { write: client });
  await review(page);
  await expect(difference(page)).toHaveText(
    `+ /mnt/media/photos ${client}(rw,${options})`,
  );
  await expect(page.locator("main")).toContainText(
    `see empty directories instead of ${photos}/raw`,
  );
  const command = page.locator("[data-command]");
  await expect(command).toContainText(
    `zfs set -- setuid=off devices=off ${photos}`,
  );
  await apply(page);
  seen = step("client").cli.photos;
  expect(seen.file).toBe("photos");
  // The export allows writing, the directory does not: neither user owns it.
  expect([seen.alice, seen.root]).toEqual([false, false]);

  await page.goto(`/shares/directory?dataset=${photos}`);
  await expect(page.locator("main")).toContainText("owner root (0)");
  for (const name of ["owner", "group"]) {
    const field = page.locator(`[name="${name}"]`);
    const alice = field.locator("option", { hasText: "alice" });
    await field.selectOption(await alice.getAttribute("value"));
  }
  await button(page, "Preview change").click();
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText("Done: change permissions");
  seen = step("client").cli.photos;
  expect([seen.alice, seen.root]).toEqual([true, false]);

  // A program that alice leaves over the network has no rights of alice here, unless someone wants it.
  const guarded = { photos: true, raw: true, alice: false };
  seen = step("programs").cli;
  expect(seen).toEqual({ ...guarded, raw: false });
  const risk = "Clients can leave programs that run on this host";
  for (const on of [true, false]) {
    await save(page, photos, {}, { programs: on, descendants: true });
    // Only the filesystem may change, so there need not be a line of the file.
    await page.goto("/shares");
    await reviewShares(page).click();
    const value = on ? "on" : "off";
    await expect(command).toContainText(
      `zfs set -- setuid=${value} devices=${value} ${photos} ${photos}/raw`,
    );
    const warned = expect(page.locator("main"));
    if (on) await warned.toContainText(risk);
    else await warned.not.toContainText(risk);
    await apply(page);
    seen = step("programs").cli;
    expect(seen).toEqual(
      on ? { photos: false, raw: false, alice: true } : guarded,
    );
  }

  await shareBetween(page, photos, ["alice", "bob"]);
  await applyToExisting(page, photos);

  // The server skips a name it cannot resolve and still reports success.
  await save(
    page,
    photos,
    { write: client, read: "missing.invalid" },
    { descendants: false },
  );
  await review(page);
  await button(page, "Apply").click();
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(page.locator("main")).toContainText("missing.invalid");
  seen = step("client").cli;
  expect(seen.active).not.toContain("invalid");
  expect(seen.photos.alice).toBe(true);

  // A change by hand between review and Apply needs a new review.
  await save(page, photos, { write: "", read: client });
  await save(page, locked, { read: client });
  await review(page);
  step("by-hand");
  await button(page, "Apply").click();
  await expect(page.locator("main")).toContainText(
    `Also becomes active: /mnt/media for ${client} (rw)`,
  );
  step("read-only-export");
  await button(page, "Apply").click();
  await expect(page.locator("main")).toContainText(
    `Also becomes active: /mnt/media for ${client} (ro)`,
  );
  await apply(page);
  seen = step("client").cli;
  expect([seen.photos.alice, seen.photos.file]).toEqual([false, "photos"]);
  expect(seen.locked.file).toBe("locked");

  // Clients of a locked filesystem get nothing, and get it back with the key.
  const key = async (action, dataset) => {
    await page.goto(`/datasets/${dataset}`);
    if (action === "Unload")
      await page.locator("#more-actions summary").click();
    await button(page, `${action} key`).click();
    const share = `zfs share -- ${dataset}`;
    const commands = expect(page.locator("[data-command]"));
    if (dataset === native) await commands.toContainText(share);
    else await commands.not.toContainText(share);
    await button(page, "Apply").click();
    await expect(heading(page)).toContainText("Done:");
  };
  // Without it the server can keep the filesystem busy, see step_lock_native.
  await page.goto("/shares");
  await button(page, "Restart NFS server").click();
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/bin/systemctl restart nfs-server",
  );
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText("Done: restart NFS server");
  await key("Unload", locked);
  await page.goto("/shares");
  await expect(
    page.locator("main tr").filter({ hasText: "/mnt/media/locked" }),
  ).toContainText("Not mounted");
  seen = step("client").cli;
  expect(seen.locked.file ?? "").not.toBe("locked");
  await key("Load", locked);
  expect(step("client").cli.locked.file).toBe("locked");
  // OpenZFS shares it too, but only when it is asked to.
  step("lock-native");
  expect(step("client").cli.native.file ?? "").not.toBe("native");
  await key("Load", native);
  expect(step("client").cli.native.file).toBe("native");

  await page.goto(`/datasets/${locked}`);
  await page.locator("#more-actions summary").click();
  await button(page, "Destroy").click();
  await expect(page.getByRole("alert")).toContainText(
    `Zino shares ${locked}. Remove its share first.`,
  );
  await page.getByRole("link", { name: "Open Shares" }).click();
  await expect(heading(page)).toHaveText("Shares");

  // Clients with NFS 4 are listed with their version, those with NFS 3 are not.
  const server = page.locator("#nfs-server");
  const own = "/etc/nfs.conf.d/zino.conf";
  for (const [version, listed] of [
    ["3", false],
    ["4.2", true],
    // Last, because the server keeps such a client until its lease ends.
    ["4.0", true],
  ]) {
    step(`connect-${version.replace(".", "-")}`);
    await page.goto("/shares");
    await page
      .getByRole("link", { name: "Clients and settings of the NFS server" })
      .click();
    await expect(server).toContainText("Clients with NFS 3 are not listed.");
    const row = server.locator("tbody tr").filter({ hasText: client });
    await expect(row).toHaveCount(listed ? 1 : 0);
    if (listed) await expect(row.locator("td").nth(1)).toHaveText(version);
    if (version === "4.0") {
      await page.goto("/shares");
      await button(page, "Restart NFS server").click();
      await expect(page.locator("main")).toContainText(
        `for about two minutes: ${client}.`,
      );
    }
    step("disconnect");
  }

  // Versions and threads count after the restart, and only if no other file has the last word.
  const settings = async (threads, versions) => {
    const save = async (name, fill) => {
      await page.goto(`/shares/nfs/change?name=${name}`);
      await fill(page.locator('[name="value"]'));
      await button(page, "Save in the draft").click();
    };
    for (const version of ["3", "4.0", "4.1", "4.2"])
      await save(`vers${version}`, (field) =>
        field.setChecked(versions.includes(version)),
      );
    await save("threads", (field) => field.fill(threads));
    if ((await heading(page).textContent()) === "Saved in the draft")
      await button(page, "Review changes").click();
  };
  step("other-conf");
  await settings("5", ["4.1", "4.2"]);
  await expect(page.getByRole("alert")).toContainText(
    "/etc/nfs.conf.d/zz-other.conf sets threads",
  );
  step("no-other-conf");
  for (const [threads, versions, kernel] of [
    ["5", ["4.1", "4.2"], "-3 +4 +4.1 +4.2 -4.0"],
    ["6", ["3"], "+3"],
    ["16", ["3", "4.0", "4.1", "4.2"], "+3 +4 +4.1 +4.2"],
  ]) {
    await settings(threads, versions);
    await expect(difference(page)).toContainText(`+ threads=${threads}`);
    await button(page, "Apply").click();
    await expect(heading(page)).toHaveText("Done: change NFS server");
    const now = step("server").cli;
    expect(now.threads).toBe(threads);
    const words = now.versions.split(" ");
    for (const word of kernel.split(" ")) expect(words).toContain(word);
    expect(now.own).toContain(`[nfsd]\nthreads=${threads}\n`);
  }
  // The kernel ignores this file, so the server does not run as wanted.
  step("ignore-conf");
  await settings("7", ["4.2"]);
  await button(page, "Apply").click();
  await expect(page.getByRole("alert")).toContainText(
    "The former ones are back.",
  );
  await expect(page.locator("main")).toContainText("threads=7, because");
  let now = step("server").cli;
  expect(now.threads).toBe("16");
  expect(now.own).toContain("threads=16\n");
  step("obey-conf");
  step("edit-conf");
  await settings("7", ["4.2"]);
  await expect(page.getByRole("alert")).toContainText(
    `${own} was changed by hand`,
  );

  // Nothing depends on Zino or on a running server from before.
  step("restart");
  seen = step("client").cli;
  expect([seen.photos.file, seen.locked.file]).toEqual(["photos", "locked"]);

  // Access ends for a client that has it mounted.
  expect(step("hold").cli.read.out).toBe("photos");
  await page.goto("/shares");
  await button(page, "Remove NFS share /mnt/media/photos").click();
  await button(page, "Review changes").click();
  await expect(difference(page)).toHaveText(
    `- /mnt/media/photos ${client}(ro,${options})`,
  );
  await apply(page);
  expect(step("held").cli.read.exit).not.toBe(0);

  // An export of the administrator moves to Zino once its line is gone.
  step("foreign");
  await takeOver(page, photos, async () => {
    await expect(page.locator("main")).toContainText(
      `/mnt/media/photos ${client}(ro,insecure,no_subtree_check)`,
    );
    await expect(page.locator("main")).toContainText("above 1023");
  });
  await review(page);
  await expect(difference(page)).toHaveText(
    `+ /mnt/media/photos ${client}(ro,${options})`,
  );
  await apply(page);
  seen = step("client").cli;
  expect(seen.photos.file).toBe("photos");
  expect(seen.active).not.toContain("insecure");

  step("edit");
  await page.goto("/shares");
  await expect(
    page.locator("main tr").filter({ hasText: "/mnt/media/locked" }),
  ).toContainText("Zino, changed by hand");
  await page.goto(`/shares/export?dataset=${photos}`);
  await page.locator('[name="read"]').fill(client);
  await button(page, "Save in the draft").click();
  await expect(page.getByRole("alert")).toContainText("was changed by hand");
  step("helper-stop");
  expect(step("client").cli.locked.file).toBe("locked");
});
