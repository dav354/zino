// Samba shares from the form to a client, and what happens past Zino.
const { test, expect } = require("@playwright/test");
const { applyToExisting, shareBetween, signIn, step } = require("./guest");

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

async function save(page, access) {
  for (const [name, right] of Object.entries(access))
    await page.locator(`[name="access:${name}"]`).selectOption(right);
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

// Name the step that hangs before the whole test ends.
test.use({ actionTimeout: 30_000 });

test("each account gets exactly what the review said", async ({ browser }) => {
  test.setTimeout(300000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);

  // Samba has to read the file first, and from the right place.
  await page.goto(form);
  await expect(page.getByRole("alert")).toContainText(
    "echo 'include = /etc/samba/zino.conf' | sudo tee -a /etc/samba/smb.conf",
  );
  step("include-early");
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

  await person(page, "Create account…", (form) =>
    form.locator('[name="name"]').fill("carol"),
  );
  await person(page, "Create group…", (form) =>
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
