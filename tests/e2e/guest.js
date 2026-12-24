// Shared by every scenario that runs against the Debian guest.
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const { expect } = require("@playwright/test");

const user = process.env.ZINO_USER;
const password = process.env.ZINO_PASSWORD;

// `zpool list -jp` run as root in the guest; byte counts stay decimal strings.
const reference = JSON.parse(
  fs.readFileSync(process.env.ZINO_REFERENCE, "utf8"),
);
const pools = Object.values(reference.pools).map((pool) => ({
  guid: pool.pool_guid,
  name: pool.name,
  health: pool.properties.health.value,
  size_bytes: pool.properties.size.value,
  allocated_bytes: pool.properties.allocated.value,
  free_bytes: pool.properties.free.value,
}));
const byteFields = ["size_bytes", "allocated_bytes", "free_bytes"];

// Same rule as the server: binary units with one decimal.
function iec(text) {
  const bytes = Number(text);
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(1)} ${units[unit]}`;
}

async function signIn(page) {
  await page.goto("/login");
  await page.getByLabel("User name").fill(user);
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).toHaveURL(/\/$/);
}

// Ask the guest harness for one fixed step; it answers with root readings.
function step(name) {
  const script =
    'printf "%s\\n" "$1" >"$2.in" && IFS= read -r line <"$2.out" && printf "%s" "$line"';
  const out = execFileSync(
    "bash",
    ["-c", script, "step", name, process.env.ZINO_CONTROL],
    {
      encoding: "utf8",
      timeout: 120_000,
    },
  );
  const reading = JSON.parse(out);
  expect(reading.step).toBe(name);
  return reading;
}

async function inventory(page) {
  const response = await page.request.get("/api/v1/inventory");
  return { status: response.status(), body: await response.json() };
}

async function tasks(page) {
  const response = await page.request.get("/api/v1/tasks");
  expect(response.status()).toBe(200);
  const body = await response.json();
  expect(body.error).toBeNull();
  return body;
}

// Same rule as the server: UTC with second precision.
const utc = (seconds) =>
  new Date(Number(seconds) * 1000).toISOString().replace(".000Z", "Z");

async function previewSnapshot(page, dataset, name, recursive) {
  await page.goto(`/changes/snapshot?dataset=${dataset}`);
  const form = page.locator('[data-form="snapshot"]');
  await form.locator('input[name="name"]').fill(name);
  if (recursive) await form.locator('input[name="recursive"]').check();
  await form.getByRole("button", { name: "Preview snapshot" }).click();
}

async function setAccess(page, dataset, others, entries) {
  await page.goto(`/shares/directory?dataset=${dataset}`);
  await page.locator('[name="owner"]').selectOption("0");
  await page.locator('[name="group_right"]').selectOption("none");
  await page.locator('[name="others_right"]').selectOption(others);
  for (const [name, right] of Object.entries(entries)) {
    const labels = page.locator("main label").filter({ hasText: `${name} (` });
    await labels.locator('select[name^="user:"]').selectOption(right);
  }
  await page.getByRole("button", { name: "Preview change" }).click();
  const command = await page.locator("[data-command]").textContent();
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText("Done: change permissions");
  return command;
}

// Two accounts that change the same files, whoever made them.
async function shareBetween(page, dataset, names) {
  expect(step("old-acl").cli.mode).toBe("0o750");
  // Linux has to ask the ACL also where it allows nobody anything.
  const denied = await setAccess(page, dataset, "read", { alice: "none" });
  expect(denied).toContain(`zfs set -- acltype=posix ${dataset}`);
  expect(step("readers").cli).toEqual({ alice: false, bob: true });
  const write = Object.fromEntries(names.map((name) => [name, "write"]));
  await setAccess(page, dataset, "none", write);
  const { local, network } = step("shared").cli;
  expect([local.exits, network.exits]).toEqual([
    [0, 0],
    [0, 0],
  ]);
  expect(local.size).toBe("line\nline\n".length);
  // Nobody runs a new file, and nobody else reads it.
  for (const { acl } of [local, network])
    expect(acl).toEqual(expect.arrayContaining(["mask::rw-", "other::---"]));
}

// Files from before the permissions follow only on request.
async function applyToExisting(page, dataset) {
  const before = step("old").cli;
  await page.goto(`/changes/permissions?dataset=${dataset}`);
  await page.locator('[name="snapshot"]').uncheck();
  await page.getByRole("button", { name: "Preview change" }).click();
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toContainText("Started:");
  await page.goto(`/datasets/${dataset}`);
  const task = page
    .locator("[data-task]")
    .filter({ hasText: "Change the permissions of all files" });
  // Without scripts the page does not follow the job.
  await expect(async () => {
    await page.reload();
    await expect(task).toContainText("Files and directories changed:", {
      timeout: 1000,
    });
  }).toPass({ timeout: 30_000 });
  const after = step("followed").cli;
  for (const name of ["outside", "mount/file"])
    expect(after[name], name).toEqual(before[name]);
  expect(after.file.owner).toBe("bob");
  expect(after.exit).toBe(0);
  const entries = (...some) => expect.arrayContaining(["other::---", ...some]);
  expect(after.file.acl).toEqual(entries("mask::rw-"));
  expect(after.script.acl).toEqual(entries("mask::rwx"));
  expect(after.directory.acl).toEqual(entries("default:mask::rwx"));
}

// The form keeps its values while the administrator removes the other definition.
async function takeOver(page, dataset, look) {
  await page.goto(`/datasets/${dataset}?tab=sharing`);
  await page.getByRole("link", { name: "Take over" }).click();
  await look();
  const save = page.getByRole("button", { name: "Save in the draft" });
  await save.click();
  await expect(page.locator("[data-reason]")).toContainText(
    /already|there first/,
  );
  step("foreign-gone");
  await save.click();
  await expect(page.locator("h1")).toHaveText("Saved in the draft");
}

module.exports = {
  applyToExisting,
  byteFields,
  iec,
  inventory,
  password,
  pools,
  previewSnapshot,
  reference,
  shareBetween,
  signIn,
  step,
  takeOver,
  tasks,
  user,
  utc,
};
