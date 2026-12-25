// Scrub and TRIM through the helper, in the browser and against native state.
const { test, expect } = require("@playwright/test");
const { inventory, pools, signIn, step, tasks } = require("./guest");

test.describe.configure({ mode: "serial" });

async function review(page, from, label, command) {
  await from.getByRole("button", { name: label, exact: true }).click();
  // With scripts the review opens in a dialog over the page.
  await expect(page.locator("h1").last()).toHaveText(`Review: ${label}`);
  await expect(page.locator("[data-command]")).toHaveText(
    `/usr/sbin/zpool ${command} -- tank`,
  );
}

async function apply(page, label) {
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1").last()).toHaveText(`Done: ${label}`);
  const close = page.getByRole("link", { name: "Close", exact: true });
  if (await close.count()) await close.click();
  return step("observe").tasks.pools.tank;
}

function checkScan(pool, state, id) {
  const scan = pool.scan_stats;
  expect(`scrub-${pool.pool_guid}-${scan.start_time}`).toBe(id);
  expect(scan.state).toBe(state === "cancelled" ? "CANCELED" : "SCANNING");
  if (state !== "cancelled")
    expect(scan.scrub_pause !== "0").toBe(state === "paused");
}

test("plain forms control a scrub and reject a plan made stale over SSH", async ({
  browser,
}) => {
  test.setTimeout(120000);
  const pool = step("helper").tasks.pools.tank;
  expect(pool.scan_stats.state).toBe("CANCELED");
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  await page.goto("/pools/tank");
  await expect(page.locator("header .mode")).toHaveCount(0);
  await review(page, page.locator("main"), "Start scrub", "scrub");
  const started = await apply(page, "Start scrub");
  const id = `scrub-${pool.pool_guid}-${started.scan_stats.start_time}`;
  checkScan(started, "running", id);
  const row = page.locator(`[data-task="${id}"]`);
  await expect(page.locator('[data-task][data-state="running"]')).toHaveCount(
    1,
  );
  await expect(row.locator("td").nth(3)).toHaveText("Zino (alice)");
  await review(page, row, "Pause scrub", "scrub -p");
  checkScan(await apply(page, "Pause scrub"), "paused", id);
  await expect(row).toHaveAttribute("data-state", "paused");
  await review(page, row, "Stop scrub", "scrub -s");
  checkScan(step("ssh-resume").tasks.pools.tank, "running", id);
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.getByRole("alert")).toContainText(
    "changed after the preview",
  );
  await expect(page.locator("main")).toContainText("Scrub: running");
  checkScan(step("observe").tasks.pools.tank, "running", id);
  await page.getByRole("button", { name: "Preview again" }).click();
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zpool scrub -s -- tank",
  );
  await page.getByRole("link", { name: "Cancel", exact: true }).click();
  // Without SSE, reload until the shared sample reflects the SSH resume.
  await expect
    .poll(async () => {
      await page.reload();
      return row.getAttribute("data-state");
    })
    .toBe("running");
  for (const [label, command, state] of [
    ["Pause scrub", "scrub -p", "paused"],
    ["Resume scrub", "scrub", "running"],
    ["Stop scrub", "scrub -s", "cancelled"],
  ]) {
    await review(page, row, label, command);
    checkScan(await apply(page, label), state, id);
    await expect(row).toHaveAttribute("data-state", state);
  }
  await expect(row.locator("form")).toHaveCount(0);
  await page.close();
});

test("TRIM on the live task row follows the same native task", async ({
  page,
}) => {
  test.setTimeout(120000);
  await signIn(page);
  await page.goto("/pools/tank");
  const id = `trim-${pools[0].guid}`;
  const row = page.locator(`[data-task="${id}"]`);
  for (const [label, command, native, state] of [
    ["Start TRIM", "trim", "ACTIVE", "running"],
    ["Suspend TRIM", "trim -s", "SUSPENDED", "paused"],
    ["Resume TRIM", "trim", "ACTIVE", "running"],
    ["Cancel TRIM", "trim -c", "CANCELED", "cancelled"],
  ]) {
    await review(
      page,
      label === "Start TRIM" ? page.locator("main") : row,
      label,
      command,
    );
    const root = await apply(page, label);
    const leaves = Object.values(root.vdevs.tank.vdevs);
    expect(leaves.map((leaf) => leaf.trim_state)).toEqual([native]);
    await expect(page.locator("[data-stream]")).toHaveText("Live.");
    await expect(row).toHaveAttribute("data-state", state);
  }
  await expect(row.locator("form")).toHaveCount(0);
});

test("the helper checks peers, refuses a pending write after restart and leaves reads available", async ({
  page,
}) => {
  const { cli } = step("peer");
  expect(cli.unchanged).toBe(true);
  expect(cli["peer-bob"].exit).toBe(1);
  expect(cli["peer-bob"].out).toContain("Permission denied");
  expect(JSON.parse(cli["peer-root"].out)).toMatchObject({
    reason: "wrong_peer",
  });
  const hello = JSON.parse(cli["peer-alice"].out);
  expect(hello).toMatchObject({ read_only: false, payload: "none" });
  expect(hello).not.toHaveProperty("reason");
  await signIn(page);
  await page.goto("/pools/tank");
  await review(page, page.locator("main"), "Start scrub", "scrub");
  step("helper-ro");
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.getByRole("alert")).toContainText("--read-only");
  expect(step("helper-stop").tasks.pools.tank.scan_stats.state).toBe(
    "CANCELED",
  );
  await page.goto("/pools/tank");
  await page
    .locator("main")
    .getByRole("button", { name: "Start scrub" })
    .click();
  await expect(page.getByRole("alert")).toContainText("sudo zino helper");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);
  expect((await inventory(page)).status).toBe(200);
  expect((await tasks(page)).tasks).not.toHaveLength(0);
});

test("the disk pages show what smartctl reads as root", async ({ page }) => {
  const { cli } = step("smart");
  const read = (disk) => JSON.parse(cli[`smart-${disk}`].out);
  await signIn(page);
  // A reading from before the new pool may still be shown for a moment.
  await expect
    .poll(async () => {
      await page.goto("/pools/drives");
      return page.locator("main").innerText();
    })
    .toContain("nvme0n1");
  const devices = page.locator('[data-section="topology"]');
  const health = page.locator('[data-section="health"]');
  const sda = page.getByRole("link", { name: "sda", exact: true });
  // The page shows it without a visit to the disk.
  await expect(devices.locator("tr").filter({ has: sda })).toContainText(
    `${read("sda").temperature.current} °C`,
  );
  await devices.getByRole("link", { name: "sda", exact: true }).click();
  await expect(page.locator("h1")).toHaveText("sda");
  await expect(page.locator("main")).toContainText("serial number zino-ata");
  await expect(health).toContainText(`${read("sda").temperature.current} °C`);
  await page.goBack();
  await devices.getByRole("link", { name: "nvme0n1", exact: true }).click();
  await expect(page.locator("main")).toContainText("serial number zino-nvme");
  const log = read("nvme0n1").nvme_smart_health_information_log;
  await expect(health).toContainText(`${log.temperature} °C`);
  await expect(page.locator("[data-verdict]")).toHaveText("No known problems.");
  step("smart-done");
});

test("a pool with data errors offers a scrub of the damaged files", async ({
  page,
}) => {
  const { worn } = step("damage").tasks.pools;
  expect(Number(worn.error_count)).toBeGreaterThan(0);
  await signIn(page);
  await page.goto("/pools/tank");
  const button = { name: "Scrub damaged files", exact: true };
  await expect(page.getByRole("button", button)).toHaveCount(0);
  await expect
    .poll(async () => {
      await page.goto("/pools/worn");
      return page.locator("[data-maintenance-state]").textContent();
    })
    .toMatch(/Data errors\s+found/);
  await page.getByRole("button", button).click();
  await expect(page.locator("[data-command]")).toHaveText(
    "/usr/sbin/zpool scrub -e -- worn",
  );
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1").last()).toHaveText(
    "Done: Scrub damaged files",
  );
  expect(step("history").cli.history.out).toContain("zpool scrub -e");
});
