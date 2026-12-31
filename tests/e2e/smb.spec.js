// Samba shares from the form to a client, and what happens past Zino.
const { test, expect } = require("@playwright/test");
const {
  applyToExisting,
  shareBetween,
  signIn,
  step,
  takeOver,
} = require("./guest");

const photos = "tank/media/photos";
const form = `/shares/smb?dataset=${photos}`;
const button = (page, name) => page.getByRole("button", { name });
const heading = (page) => page.locator("h1");
const main = (page) => page.locator("main");
// Also in the harness.
const word = "only for this guest";
const rights = ({ alice, bob }) => [
  alice.read,
  alice.write,
  bob.read,
  bob.write,
];

async function save(page, access, grant = false) {
  for (const [name, right] of Object.entries(access))
    await page.locator(`[name="access:${name}"]`).selectOption(right);
  await expect(page.locator('[name="grant"]')).toBeChecked();
  await page.locator('[name="grant"]').setChecked(grant);
  await button(page, "Save in the draft").click();
  // The whole page, so that a refusal shows its reason.
  await expect(main(page)).toContainText("Saved in the draft");
}

async function review(page) {
  await page.goto("/shares");
  await button(page, "Review").click();
  await expect(page.locator("[data-difference]")).toBeVisible();
}

async function apply(page) {
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText("Done: change SMB shares");
}

async function account(page, name, action, fill = async () => {}) {
  await page.goto("/accounts");
  const row = page
    .locator('[data-section="accounts"] tbody tr')
    .filter({ hasText: name });
  const change = row.getByRole("button", { name: action });
  if (!(await change.isVisible())) await row.locator("summary").click();
  await change.click();
  await fill();
  await button(page, "Apply").click();
  await expect(heading(page)).toContainText("Done:");
}

async function person(page, link, fill) {
  await page.goto("/accounts");
  await page.getByRole("link", { name: link }).click();
  await fill(page.locator("main form.fields"));
  await button(page, "Preview change").click();
  await button(page, "Apply").click();
  await expect(heading(page)).toContainText("Done:");
}

// A filesystem that alice may change and bob may read, with its share, in one review.
async function together(page, name) {
  await page.goto("/changes/create?dataset=tank/media");
  await page.locator('[name="name"]').fill(name);
  await page.getByText("Permissions and shares").click();
  for (const [account, right] of [
    ["alice", "write"],
    ["bob", "read"],
  ]) {
    const labels = page
      .locator("main label")
      .filter({ hasText: `${account} (` });
    await labels.locator('select[name^="user:"]').selectOption(right);
    await page.locator(`[name="access:${account}"]`).selectOption(right);
  }
  await page.locator('[name="others_right"]').selectOption("none");
  await button(page, "Preview creation").click();
  for (const command of [
    `zfs create -- tank/media/${name}`,
    `zfs set -- acltype=posix tank/media/${name}`,
    "smbcontrol smbd reload-config",
  ])
    await expect(page.locator("[data-command]")).toContainText(command);
  await expect(main(page)).not.toContainText("do not allow it");
  await button(page, "Apply").click();
}

// Former versions, Time Machine and guests, each from the second machine.
async function options(page) {
  const media = "/shares/smb?dataset=tank/media";
  step("former");
  await page.goto(`${form}&share=photos`);
  const versions = page.locator('[name="versions"]');
  await expect(versions).toContainText("auto-%Y-%m-%d-%H%M, 1 of 2 snapshots");
  await versions.selectOption("utc:auto-%Y-%m-%d-%H%M");
  await page.locator('[name="mac"]').check();
  await page.locator('[name="time_machine"]').fill("100");
  await save(page, {});
  await page.goto(media);
  await expect(page.locator('[name="mac"]')).toBeChecked();
  await page.locator('[name="guests"]').selectOption("read");
  await save(page, {});
  await review(page);
  await expect(main(page)).toContainText("avahi-daemon is not running");
  await expect(main(page)).toContainText(
    "Everyone in the network can read the files of media without a password.",
  );
  await expect(main(page)).not.toContainText("still refuses guests");
  step("start-avahi");
  await review(page);
  await expect(main(page)).not.toContainText("avahi-daemon is not running");
  await apply(page);
  const seen = step("options").cli;
  const said = JSON.stringify(seen);
  expect(seen.current.out, said).toContain("current");
  expect(seen.changed.out, said).toContain("former");
  expect(seen.deleted.out, said).toContain("former");
  expect(seen.written.exit, said).not.toBe(0);
  expect(seen.guest_reads.out, said).toContain("public");
  expect(seen.guest_writes.exit, said).not.toBe(0);
  expect(seen.guest_elsewhere.exit, said).not.toBe(0);
  console.log(`announced after a reload: ${seen.announced}`);
  step("restart");
  console.log(`announced after a restart: ${step("options").cli.announced}`);

  // Back to the plain share, in the file that former versions of Zino wrote.
  await page.goto("/shares");
  await button(page, "Remove SMB share media").click();
  await page.goto(`${form}&share=photos`);
  await versions.selectOption("");
  await page.locator('[name="mac"]').uncheck();
  await page.locator('[name="time_machine"]').fill("");
  await save(page, {});
  await review(page);
  await apply(page);
  const plain = step("client").cli;
  expect(plain.own).not.toMatch(/vfs|guest|fruit|shadow/);
  expect(rights(plain)).toEqual([true, true, true, true]);
}

// Name the step that hangs before the whole test ends.
test.use({ actionTimeout: 30_000 });

test("each account gets exactly what the review said", async ({ browser }) => {
  test.setTimeout(300000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);

  // Samba has to read the file first, and from the right place.
  await page.goto(form);
  await expect(page.getByRole("alert")).toContainText(
    "echo 'include = /etc/samba/zino.conf' >> /etc/samba/smb.conf",
  );
  step("include-early");
  // Samba refuses the share after the filesystem and its permissions are there.
  await together(page, "refused");
  await expect(page.getByRole("alert")).toContainText(
    "Done: the filesystem and the permissions. The SMB share failed:",
  );
  await expect(main(page)).toContainText("[global]");
  await page.goto(form);
  await save(page, { alice: "write", bob: "read" });
  await review(page);
  await button(page, "Apply").click();
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(main(page)).toContainText("[global]");
  let seen = step("client").cli;
  expect(seen.own).toBe("");
  expect(rights(seen)).toEqual([false, false, false, false]);

  step("include");
  await review(page);
  await expect(main(page)).toContainText("alice may write to the share photos");
  await expect(main(page)).toContainText("bob cannot use photos yet");
  await apply(page);
  seen = step("client").cli;
  expect(seen.own).toContain("[photos]");
  // The share allows writing, the directory does not: alice does not own it yet.
  expect(rights(seen), JSON.stringify(seen)).toEqual([
    true,
    false,
    false,
    false,
  ]);

  // Nobody gets in without a password that Samba knows.
  await account(page, "bob", "Set SMB password of bob", async () => {
    await page.locator('[name="passphrase"]').fill(word);
    await page.locator('[name="repeat_passphrase"]').fill(word);
  });
  expect(rights(step("client").cli)).toEqual([true, false, true, false]);
  await account(page, "bob", "Disable");
  expect(rights(step("client").cli)).toEqual([true, false, false, false]);
  await account(page, "bob", "Enable");

  await page.goto(`/shares/directory?dataset=${photos}`);
  const owner = page.locator('[name="owner"]');
  const alice = owner.locator("option", { hasText: "alice" });
  await owner.selectOption(await alice.getAttribute("value"));
  await button(page, "Preview change").click();
  await button(page, "Apply").click();
  await expect(heading(page)).toHaveText("Done: change permissions");
  expect(rights(step("client").cli)).toEqual([true, true, true, false]);

  // The empty directory below the mountpoint stays hidden.
  step("unmount-photos");
  seen = step("client").cli;
  expect(rights(seen), JSON.stringify(seen)).toEqual([
    false,
    false,
    false,
    false,
  ]);
  step("mount-photos");
  expect(rights(step("client").cli)).toEqual([true, true, true, false]);

  // New files are open to everyone who may write to the directory.
  step("group");
  expect(Number(step("client").cli.alice.mode) & 0o060).toBe(0o060);

  await page.goto(`${form}&share=photos`);
  await save(page, { alice: "write", bob: "write" });
  await review(page);
  await apply(page);
  await shareBetween(page, photos, ["alice", "bob"]);
  await applyToExisting(page, photos);
  await options(page);

  await person(page, "Create account", (form) =>
    form.locator('[name="name"]').fill("carol"),
  );
  await person(page, "Create group", (form) =>
    form.locator('[name="name"]').fill("team"),
  );
  await person(page, "Add a member to team", (form) =>
    form.locator('[name="name"]').selectOption("carol"),
  );
  const { uid, password, ...carol } = step("people").cli;
  expect(uid).toBeGreaterThanOrEqual(1000);
  expect(password).toMatch(/^[!*]/);
  expect(carol).toEqual({
    shell: "/usr/sbin/nologin",
    home: false,
    groups: ["carol", "team"],
  });
  // With her SMB password anyone could set the Linux password of a member of sudo.
  step("sudo");
  await page.goto("/accounts");
  await expect(main(page)).toContainText(/the SMB password of [^.]*carol\./);
  await expect(main(page)).toContainText("unix password sync = no");
  await expect(button(page, "Set SMB password of carol")).toHaveCount(0);
  await expect(button(page, "Set SMB password of bob")).toHaveCount(1);
  step("no-sync");
  await account(page, "carol", "Set SMB password of carol", async () => {
    await page.locator('[name="passphrase"]').fill(word);
    await page.locator('[name="repeat_passphrase"]').fill(word);
  });

  await page.goto(`${form}&share=photos`);
  await save(page, { alice: "read", bob: "none" });
  await review(page);
  await apply(page);
  expect(rights(step("client").cli)).toEqual([true, false, false, false]);

  // Access ends for a client that is connected.
  step("hold");
  await page.goto("/shares");
  await button(page, "Remove SMB share photos").click();
  await button(page, "Review changes").click();
  await expect(main(page)).toContainText("Disconnects 10.99.0.2 from photos.");
  await apply(page);
  const held = step("held").cli;
  expect(held.reads, held.answer).toBe(1);

  // A share of the administrator moves to Zino once its section is gone.
  step("foreign");
  await takeOver(page, photos, async () => {
    for (const text of ["[photos]", "comment = by hand", "force user = bob"])
      await expect(main(page)).toContainText(text);
    await expect(page.locator('[name="access:alice"]')).toHaveValue("write");
  });
  await review(page);
  await apply(page);
  seen = step("client").cli;
  expect(seen.own).toContain("[photos]");
  expect(rights(seen), JSON.stringify(seen)).toEqual([
    true,
    true,
    false,
    false,
  ]);
  await page.goto("/shares");
  await button(page, "Remove SMB share photos").click();
  await button(page, "Review changes").click();
  await apply(page);

  await together(page, "inbox");
  await expect(heading(page)).toHaveText(
    "Done: create filesystem tank/media/inbox",
  );
  const { refused, ...inbox } = step("together").cli;
  expect(inbox).toEqual({
    alice: { write: true, read: true },
    bob: { write: false, read: true },
  });
  // With an ACL the group bits show its mask.
  expect(refused.mode).toBe("0o770");
  expect(refused.acl).toEqual(
    expect.arrayContaining(["user:alice:rwx", "user:bob:r-x", "other::---"]),
  );
  await page.goto("/shares");
  await button(page, "Remove SMB share inbox").click();
  await button(page, "Review changes").click();
  await apply(page);

  // The share brings the permission along that alice lacks, but only for the directory.
  step("given");
  await page.goto("/shares/smb?dataset=tank/media/given");
  await save(page, { alice: "write" }, true);
  await review(page);
  await expect(page.locator("[data-command]")).toContainText(
    "setfacl --set u::rwx,u:",
  );
  await expect(main(page)).toContainText(
    "Files that are there keep their permissions.",
  );
  await expect(main(page)).not.toContainText("do not allow it");
  await apply(page);
  await expect(main(page)).not.toContainText("Warning:");
  expect(step("give").cli).toEqual({
    reads: true,
    writes: true,
    overwrites: false,
    mode: "0o644",
  });
  await page.goto("/shares");
  await button(page, "Remove SMB share given").click();
  await button(page, "Review changes").click();
  await apply(page);

  // A stopped server offers the share once it starts, also without Zino.
  step("stop-smbd");
  await page.goto(form);
  await save(page, { bob: "read" });
  await review(page);
  await expect(main(page)).toContainText("Samba is not running.");
  await apply(page);
  step("restart");
  expect(rights(step("client").cli)).toEqual([false, false, true, false]);

  step("edit");
  await page.goto("/shares");
  await expect(
    page.locator("main tr").filter({ hasText: "photos" }),
  ).toContainText("Zino, changed by hand");
  await page.goto(form);
  await expect(page.getByRole("alert")).toContainText("was changed by hand");
  step("helper-stop");
  expect(rights(step("client").cli)).toEqual([false, false, true, false]);
});
