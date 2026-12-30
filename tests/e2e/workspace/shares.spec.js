// The shares of the invented NAS, across the host and at one dataset.
const { test, expect } = require("@playwright/test");

test("a share leads to its dataset and back to all shares", async ({
  page,
}) => {
  await page.goto("/");
  const all = page.getByRole("link", { name: "Shares" });
  await all.click();
  await expect(all).toHaveAttribute("aria-current", "page");
  const main = page.locator("main");
  const shares = main.locator('[data-section^="shares"]');
  await expect(shares.locator("tbody tr")).toHaveCount(7);
  await shares.getByRole("columnheader", { name: "State" }).first().click();
  await expect(shares.locator("tbody tr").first()).toContainText("Active");
  await shares.getByRole("link", { name: "demo-media/photos" }).click();
  await expect(page).toHaveURL("/datasets/demo-media/photos?tab=sharing");
  await expect(shares.locator("tbody tr")).toHaveCount(1);
  await expect(shares.locator("tbody tr")).toContainText("alex (write)");
  await page.goBack();
  await expect(shares.locator("tbody tr")).toHaveCount(7);
});

const vault = "/datasets/demo-media/vault?tab=sharing";
const path = "/srv/media/vault";
const options = "sync,root_squash,sec=sys,no_subtree_check,mountpoint";

test("an export goes through the form, the draft and the review", async ({
  page,
}) => {
  const problems = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  const dialog = page.getByRole("dialog");
  const draft = page.getByRole("group", { name: "Draft of shares" });
  const lines = dialog.locator("[data-difference]");
  const close = () => dialog.getByRole("link", { name: "Close" }).click();
  await page.goto(vault);
  await page.getByRole("link", { name: "Export over NFS" }).click();
  const write = dialog.locator('[name="write"]');
  await write.fill("10.20.0.300");
  await expect(dialog.locator("[data-live-command]")).toHaveText(
    `${path} 10.20.0.300(rw,${options})`,
  );
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await expect(dialog.getByRole("alert")).toContainText("10.20.0.300");
  await write.fill("10.20.0.15");
  const programs = dialog.getByLabel("setuid, devices");
  await expect(programs).toHaveValue("off");
  // Both values stand there under their real names, with what the faster one costs.
  const writes = dialog.locator('[name="asynchronous"]');
  await expect(writes.locator("option")).toHaveText([/^sync: /, /^async: /]);
  await expect(dialog).toContainText("when the power fails, data is lost");
  await writes.selectOption("on");
  await expect(dialog.locator("[data-live-command]")).toContainText("rw,async");
  await writes.selectOption("off");
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await expect(dialog.locator("h1")).toHaveText("Saved in the draft");
  await close();
  // Every page now asks for the review, also one that was not reloaded.
  await expect(draft).toContainText("1 change to shares not applied yet");
  await page.locator('#tree a[href="/pools/demo-media"]').click();
  await expect(page).toHaveURL("/pools/demo-media");
  await draft.getByRole("button", { name: "Review" }).click();
  await expect(lines).toHaveText(`+ ${path} 10.20.0.15(rw,${options})`);
  await expect(dialog.locator("[data-command]")).toHaveText(
    "zfs set -- setuid=off devices=off demo-media/vault\n/usr/sbin/exportfs -ra",
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: change NFS exports");
  await close();
  await expect(draft).toHaveCount(0);
  await expect(
    page
      .locator('[data-task^="zino-"]')
      .filter({ hasText: "Change NFS exports" }),
  ).toHaveAttribute("data-state", "completed");

  // Take it back from the list of all shares, once in vain.
  await page.goto("/shares");
  const row = page
    .locator('[data-section^="shares"] tbody tr')
    .filter({ hasText: path });
  await expect(row).toContainText("Zino");
  await expect(row).toContainText(/\S+:\/srv\/media\/vault/);
  const remove = row.getByRole("button", { name: `Remove NFS share ${path}` });
  await remove.click();
  await close();
  // Discard asks first, and says whose changes would be lost.
  const discard = draft.getByRole("link", { name: "Discard" });
  await discard.click();
  await expect(dialog).toContainText("alice");
  await dialog.getByRole("link", { name: "Keep" }).click();
  await expect(discard).toBeFocused();
  await discard.click();
  await dialog.getByRole("button", { name: "Discard" }).click();
  await close();
  await expect(draft).toHaveCount(0);
  await remove.click();
  await dialog.getByRole("button", { name: "Review changes" }).click();
  await expect(lines).toHaveText(`- ${path} 10.20.0.15(rw,${options})`);
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: change NFS exports");
  await close();
  await expect(row).toHaveCount(0);
  expect(problems).toEqual([]);
});

test("the NFS server restarts from its button", async ({ page }) => {
  await page.goto("/shares");
  const button = page.getByRole("button", { name: "Restart NFS server" });
  await button.click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.locator("[data-command]")).toHaveText(
    "/usr/bin/systemctl restart nfs-server",
  );
  await expect(dialog).toContainText("This interrupts every NFS client.");
  await dialog.getByRole("link", { name: "Cancel" }).click();
  await expect(button).toBeFocused();
});

test("a share of another file says what has to go first", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  const foreign = dialog.locator('[data-section="foreign"]');
  await page.goto("/datasets/demo-media/library/films?tab=sharing");
  await page.getByRole("link", { name: "Take over NFS share" }).click();
  await expect(foreign).toContainText(
    "/srv/media/library/films 10.20.0.0/24(ro,mountpoint)",
  );
  await dialog.locator('[name="read"]').fill("10.20.0.7");
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await expect(dialog.getByRole("alert")).toContainText(
    "/etc/exports already exports /srv/media/library/films.",
  );
  await expect(foreign).toBeVisible();
  await expect(dialog.locator('[name="read"]')).toHaveValue("10.20.0.7");
  await dialog.getByRole("link", { name: "Cancel" }).click();

  await page.goto("/datasets/demo-media/library/music?tab=sharing");
  await page.getByRole("link", { name: "Take over SMB share" }).click();
  await expect(foreign).toContainText("[music]");
  await expect(foreign).toContainText("Guests get in only if you choose so.");
  await expect(dialog.getByLabel("Name")).toHaveValue("music");
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await expect(dialog.getByRole("alert")).toBeVisible();
  await expect(
    page.getByRole("group", { name: "Draft of shares" }),
  ).toHaveCount(0);
});

test("the NFS server shows its clients and changes its threads", async ({
  page,
}) => {
  await page.goto("/shares");
  const server = page.locator("#nfs-server");
  const clients = server.locator('[data-section="nfs-clients"] tbody tr');
  await expect(clients).toHaveCount(2);
  await expect(clients.first()).toContainText("10.20.0.15");
  await expect(server).toContainText("Clients with NFS 3 are not listed.");
  const cell = (name) => server.locator(`#value-${name}`);
  const threads = cell("threads");
  const edit = (name) => server.locator(`#value-${name}-edit`);
  await expect(threads).toHaveText("16");

  const dialog = page.getByRole("dialog");
  const draft = page.getByRole("group", { name: "Draft of the NFS server" });
  const box = async (version) => {
    const value = cell(`vers${version}`);
    await edit(`vers${version}`).press("Enter");
    await expect(value.getByRole("checkbox")).toBeFocused();
    await page.keyboard.press("Space");
    await page.keyboard.press("Enter");
    return value;
  };
  for (const version of ["3", "4-0", "4-1"])
    await expect(await box(version)).toContainText("on → off");
  await expect((await box("4-2")).getByRole("alert")).toHaveText(
    "Leave at least one version on.",
  );
  await page.keyboard.press("Escape");
  await expect(draft).toContainText("3 changes to the NFS server");
  for (const version of ["vers3", "vers4.0", "vers4.1"])
    await server
      .getByRole("button", { name: `Take ${version} out of the draft` })
      .click();
  await expect(draft).toHaveCount(0);

  const change = async (count) => {
    await edit("threads").click();
    await cell("threads").getByRole("textbox").fill(count);
    await page.keyboard.press("Enter");
    await expect(cell("threads")).toContainText(`→ ${count}`);
    await draft.getByRole("button", { name: "Review" }).click();
    await expect(dialog.locator("[data-difference]")).toContainText(
      `+ threads=${count}`,
    );
    await expect(dialog).toContainText("two minutes: 10.20.0.16.");
    await dialog.getByRole("button", { name: "Apply" }).click();
    await expect(dialog.locator("h1")).toHaveText("Done: change NFS server");
    await dialog.getByRole("link", { name: "Close" }).click();
    await expect(threads).toHaveText(count);
    await expect(draft).toHaveCount(0);
  };
  await change("24");
  // Other tests expect the server as it was.
  await change("16");
});

test("existing files get the permissions after a snapshot", async ({
  page,
}) => {
  await page.goto("/datasets/demo-media/downloads?tab=sharing");
  await page.locator("#more-sharing summary").click();
  await page.locator("#action-existing").click();
  const dialog = page.locator("dialog");
  await expect(dialog.getByLabel("Take a snapshot first")).toBeChecked();
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog).toContainText("Snapshot first: demo-media/downloads@");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toContainText(
    "Started: change the permissions of all files",
  );
  await dialog.getByRole("link", { name: "Close" }).click();
  // Later tests use this dataset as well. The work takes four seconds here.
  const task = page
    .locator("[data-task]")
    .filter({ hasText: "Change the permissions of all files" });
  await expect(task.locator('[data-field="state"]')).toHaveText("completed", {
    timeout: 20_000,
  });
});

test("the owner of a top directory is chosen by name", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  await page.goto(vault);
  await page.locator("#more-sharing summary").click();
  await page.getByRole("link", { name: "Owner and permissions" }).click();
  await dialog.locator('[name="owner"]').selectOption("alex (1000)");
  await dialog.locator('[name="group"]').selectOption("family (1100)");
  await dialog.getByLabel("Group may").selectOption("read and write");
  await dialog.getByLabel("Others may").selectOption("no access");
  await dialog.getByLabel("Pass on the group").check();
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.locator("[data-command]")).toHaveText(
    `chown 1000:1100 ${path}\nchmod 2770 ${path}`,
  );
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: change permissions");
  await page.goto(vault);
  await page.locator("#more-sharing summary").click();
  await page.getByRole("link", { name: "Owner and permissions" }).click();
  await expect(dialog).toContainText(
    "Now: owner alex (1000), group family (1100), mode 2770",
  );
});

test("a Samba share names its accounts, and a new name ends the old share", async ({
  page,
}) => {
  const problems = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  const dialog = page.getByRole("dialog");
  const apply = async (heading) => {
    await dialog.getByRole("button", { name: "Apply" }).click();
    await expect(dialog.locator("h1")).toHaveText(heading);
    await dialog.getByRole("link", { name: "Close" }).click();
  };
  await page.goto("/datasets/demo-media/downloads?tab=sharing");
  await page.getByRole("link", { name: "Share over SMB" }).click();
  await expect(dialog.getByLabel("Name")).toHaveValue("downloads");
  await dialog.getByLabel("Name").fill("photos");
  await dialog.getByLabel("alex").selectOption("read and write");
  await dialog.getByLabel("Group family").selectOption("read");
  await expect(dialog.locator("[data-live-command]")).toContainText(
    "valid users = @family alex",
  );
  const save = dialog.getByRole("button", { name: "Save in the draft" });
  await save.click();
  await expect(dialog.getByRole("alert")).toContainText(
    "Another Samba file already defines the share photos.",
  );
  await expect(dialog.getByLabel("alex")).toHaveValue("write");
  await dialog.getByLabel("Name").fill("downloads");
  await save.click();
  await dialog.getByRole("button", { name: "Review changes" }).click();
  await expect(dialog.locator("[data-difference]")).toContainText(
    "+ [downloads]",
  );
  await expect(dialog.locator("[data-state]")).toContainText(
    "Files that are there keep their permissions.",
  );
  await apply("Done: change SMB shares");

  const row = page.locator('[data-section^="shares"] tbody tr');
  await expect(row).toContainText("@family (read), alex (write)");
  await row.getByRole("link", { name: "Change SMB share" }).click();
  await dialog.getByLabel("Name").fill("Files");
  await save.click();
  await dialog.getByRole("button", { name: "Review changes" }).click();
  await expect(dialog.locator("[data-state]")).toContainText(
    "Disconnects 10.20.0.15 from downloads.",
  );
  await apply("Done: change SMB shares");
  await expect(row).toContainText("Files");
  await expect(row).toHaveCount(1);

  await row.getByRole("button", { name: "Remove SMB share Files" }).click();
  await dialog.getByRole("link", { name: "Close" }).click();
  // The page behind the dialog already knows about the draft.
  await page.locator("#review-shares").click();
  await apply("Done: change SMB shares");
  await expect(page.locator("main")).toContainText(
    "This dataset is not shared.",
  );
  expect(problems).toEqual([]);
});

test("a share for guests and Macs says what follows", async ({ page }) => {
  const problems = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  const dialog = page.getByRole("dialog");
  await page.goto("/datasets/demo-media/vault?tab=sharing");
  await page.getByRole("link", { name: "Share over SMB" }).click();
  await dialog.getByLabel("alex").selectOption("read and write");
  await dialog.getByLabel("guest ok").selectOption("read");
  await dialog
    .getByLabel("shadow_copy2")
    .selectOption("daily-%Y-%m-%d, 7 of 7 snapshots");
  await dialog.getByRole("checkbox", { name: "fruit" }).check();
  await dialog.getByLabel("fruit:time machine").fill("500");
  await expect(dialog.locator("[data-live-command]")).toContainText(
    "fruit:time machine max size = 500G",
  );
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await dialog.getByRole("button", { name: "Review changes" }).click();
  await expect(dialog).toContainText(
    "Without a password, everyone in the network can read files.",
  );
  await expect(dialog.locator("[data-state]")).toContainText("deleted since");
  await dialog.getByRole("link", { name: /Close|Cancel/ }).click();
  await page.goto("/shares");
  await page.getByRole("link", { name: "Discard" }).click();
  await dialog.getByRole("button", { name: "Discard" }).click();
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(page.locator("#review-shares")).toHaveCount(0);
  expect(problems).toEqual([]);
});

test("an SMB password is set in the dialog", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  await page.goto("/accounts");
  const accounts = page.locator('[data-section="accounts"]');
  const kim = accounts.locator("tbody tr").filter({ hasText: "kim" });
  await expect(kim).toContainText("Disabled");
  await kim.getByRole("button", { name: "Set SMB password of kim" }).click();
  const password = dialog.getByLabel("Password", { exact: true });
  await password.fill("long enough");
  await dialog.getByLabel("Repeat password").fill("long enough");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: set SMB password");
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(kim).toContainText("Active");
  // Back to what the other tests expect.
  await kim.locator("summary").click();
  await kim.getByRole("button", { name: "Disable" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: disable SMB account");
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(kim).toContainText("Disabled");
});

test("an account is created and joins a group", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  const apply = async (heading) => {
    await dialog.getByRole("button", { name: "Preview change" }).click();
    await dialog.getByRole("button", { name: "Apply" }).click();
    await expect(dialog.locator("h1")).toHaveText(heading);
    await dialog.getByRole("link", { name: "Close" }).click();
  };
  await page.goto("/accounts");
  await page.getByRole("link", { name: "Create account" }).click();
  await dialog.getByLabel("Name").fill("Eve");
  await dialog.getByRole("button", { name: "Preview change" }).click();
  await expect(dialog.getByRole("alert")).toContainText("lowercase");
  await dialog.getByLabel("Name").fill("eve");
  await apply("Done: create account");
  const people = page.locator('[data-section="accounts"] tbody tr');
  await expect(people.filter({ hasText: "eve" })).toHaveCount(1);

  await page.getByRole("link", { name: "Add a member to family" }).click();
  await dialog.getByLabel("Account").selectOption("eve");
  await apply("Done: add group member");
  const family = page
    .locator('[data-section="groups"] tbody tr')
    .filter({ hasText: "family" });
  await expect(family).toContainText("alex, kim, eve");
  await family.locator("summary").click();
  await family.getByRole("button", { name: "Remove eve" }).click();
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(dialog.locator("h1")).toHaveText("Done: remove group member");
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(family).not.toContainText("eve");
});

test("a new share brings the permission that it needs", async ({ page }) => {
  const dialog = page.getByRole("dialog");
  await page.goto("/shares");
  await page.getByRole("link", { name: "Add share" }).click();
  await dialog.getByLabel("Dataset").selectOption("demo-media/downloads");
  await dialog.getByRole("button", { name: "Share over SMB" }).click();
  await dialog.getByLabel("kim").selectOption("write");
  const grant = dialog.getByLabel("Adjust permissions");
  await expect(grant).toBeChecked();
  const command = dialog.locator("[data-live-command]");
  await expect(command).toContainText("/srv/media/downloads");
  await expect(command).toContainText(/setfacl|chown|chmod/);
  await grant.uncheck();
  await expect(command).not.toContainText(/setfacl|chown|chmod/);
  await grant.check();
  await dialog.getByRole("button", { name: "Save in the draft" }).click();
  await dialog.getByRole("button", { name: "Review changes" }).click();
  await expect(dialog.locator("[data-command]")).toContainText(
    /setfacl|chown|chmod/,
  );
  await expect(dialog).toContainText(
    "Files that are there keep their permissions.",
  );
  await expect(dialog.getByText("Warning:")).toHaveCount(0);

  // Without it the review warns and leads to the page that changes it.
  await dialog.getByRole("link", { name: "Cancel" }).click();
  await page.goto("/shares/smb?dataset=demo-media/downloads&share=downloads");
  await page.getByLabel("Adjust permissions").uncheck();
  await page.getByRole("button", { name: "Save in the draft" }).click();
  await page.goto("/shares");
  const draft = page.getByRole("group", { name: "Draft of shares" });
  await draft.getByRole("button", { name: "Review" }).click();
  await expect(dialog.locator(".warning").first()).toContainText("Warning:");
  await dialog
    .getByRole("link", { name: /^Edit the permissions of|^Owner and/ })
    .first()
    .click();
  await expect(dialog.locator('[name="owner"]')).toBeVisible();
  await dialog.getByRole("link", { name: "Cancel" }).click();

  // One change leaves the draft on its own.
  await draft.getByRole("button", { name: "Review" }).click();
  await dialog
    .getByRole("button", { name: /^Take out: / })
    .first()
    .click();
  await dialog.getByRole("link", { name: "Close" }).click();
  await expect(draft).toHaveCount(0);
});
