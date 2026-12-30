// Healthy pool summary and access contract, checked against an independent guest reading.
const { test, expect } = require("@playwright/test");
const { background } = require("./contrast");
const {
  byteFields,
  iec,
  inventory,
  password,
  pools,
  signIn,
  step,
  tasks,
  user,
} = require("./guest");

test.describe.configure({ mode: "serial" });

test("the guest reports one healthy pool", () => {
  expect(pools).toHaveLength(1);
  expect(pools[0]).toMatchObject({ name: "tank", health: "ONLINE" });
});

test("anonymous visitors see only the sign-in form", async ({ page }) => {
  await page.goto("/");
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByLabel("User name")).toHaveValue("");
  await expect(page.getByLabel("User name")).toBeFocused();
  await expect(page.getByLabel("Password")).toBeVisible();
  await expect(page.locator("body")).not.toContainText(user);
  await expect(page.locator("body")).not.toContainText("tank");
  for (const path of [
    "/api/v1/pools",
    "/api/v1/inventory",
    "/api/v1/tasks",
    "/api/v1/history",
    "/api/v1/events",
  ]) {
    const api = await page.request.get(path);
    expect(api.status(), path).toBe(401);
    expect(await api.text()).not.toContain("tank");
  }
});

test("a wrong name or password is refused without a session", async ({
  page,
}) => {
  for (const [name, secret] of [
    [user, `not-${password}`],
    ["root", password],
  ]) {
    await page.goto("/login");
    await page.getByLabel("User name").fill(name);
    await page.getByLabel("Password").fill(secret);
    await page.getByRole("button", { name: "Sign in" }).click();
    await expect(page.getByRole("alert")).toHaveText("Sign-in failed.");
  }
  expect(await page.context().cookies()).toEqual([]);
  expect((await page.request.get("/api/v1/pools")).status()).toBe(401);
});

test("browser, API and guest agree on the pool", async ({ page }) => {
  await signIn(page);
  await expect(page.locator("main tr[data-pool]")).toHaveCount(pools.length);
  for (const pool of pools) {
    const row = page.locator(`tr[data-pool="${pool.name}"]`);
    await expect(row).toHaveAttribute("data-guid", pool.guid);
    await expect(row.locator('[data-field="health"]')).toHaveText(pool.health);
    for (const field of byteFields) {
      const cell = row.locator(`[data-field="${field}"]`);
      await expect(cell).toHaveAttribute("data-bytes", pool[field]);
      await expect(cell).toHaveText(iec(pool[field]));
    }
  }
  await expect(page.getByText("read-only")).toBeVisible();
  // The only form is sign-out; there are no storage controls.
  await expect(page.locator("form")).toHaveCount(1);
  await expect(
    page.locator(
      "main button:not(th button, .segments *, .disclose), header button",
    ),
  ).toHaveText(["Sign out"]);

  const api = await page.request.get("/api/v1/pools");
  expect(api.status()).toBe(200);
  const body = await api.json();
  expect(body.observed_at).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
  const listed = body.pools.map((pool) => ({
    ...pool,
    ...Object.fromEntries(
      byteFields.map((field) => [field, String(pool[field])]),
    ),
  }));
  expect(listed).toEqual(pools);
});

test("signed-in pages offer the same appearance choices", async ({ page }) => {
  await signIn(page);
  await page.getByRole("link", { name: "Settings" }).click();
  const theme = page.getByRole("combobox", { name: "Theme" });
  await expect(theme.locator("option")).toHaveCount(17);
  await theme.selectOption("gruvbox-dark");
  await page.getByRole("link", { name: pools[0].name }).first().click();
  await expect(page.locator("html")).toHaveAttribute(
    "data-theme",
    "gruvbox-dark",
  );
  expect(await background(page)).toBe("rgb(40, 40, 40)");
  await expect(page.locator("form")).toHaveCount(1);
  await expect(
    page.locator(
      "main button:not(th button, .segments *, .disclose), header button",
    ),
  ).toHaveText(["Sign out"]);
  await page.locator("#user-menu summary").click();
  await page.getByRole("button", { name: "Sign out" }).click();
  // The sign-in page keeps the tab's appearance without offering the controls.
  await expect(page.locator("html")).toHaveAttribute(
    "data-theme",
    "gruvbox-dark",
  );
  await expect(page.getByRole("combobox")).toHaveCount(0);
});

test("the inventory reads every section as the unprivileged user", async ({
  page,
}) => {
  await signIn(page);
  const response = await page.request.get("/api/v1/inventory");
  expect(response.status()).toBe(200);
  const body = await response.json();
  for (const section of [
    "pools",
    "topology",
    "features",
    "datasets",
    "properties",
  ]) {
    expect(body[section], section).toHaveProperty("data");
  }
  expect(body.versions.userland.data).toMatch(/^zfs-/);
  expect(body.versions.module.data).toMatch(/^zfs-kmod-/);
  const [pool] = pools;
  expect(body.pools.data.map((p) => p.guid)).toEqual([pool.guid]);
  expect(body.topology.data[pool.name].guid).toBe(pool.guid);
  expect(body.features.data[pool.guid].name).toBe(pool.name);
  expect(body.datasets.data[pool.name].type).toBe("filesystem");
  expect(body.properties.data[pool.name].guid).toBe(
    body.datasets.data[pool.name].guid,
  );
});

test("the tree leads to pool and dataset details that match the API", async ({
  page,
}) => {
  await signIn(page);
  const inventory = await (await page.request.get("/api/v1/inventory")).json();
  const [pool] = pools;
  await page
    .getByRole("navigation")
    .getByRole("link", { name: pool.name })
    .click();
  await expect(page).toHaveURL(new RegExp(`/pools/${pool.name}$`));
  await expect(page.locator(`main [data-guid="${pool.guid}"]`)).toBeVisible();
  for (const vdev of Object.values(inventory.topology.data[pool.name].vdevs)) {
    await expect(page.locator(`tr[data-vdev="${vdev.name}"]`)).toContainText(
      vdev.state,
    );
  }
  await page.getByText("Properties and feature flags").click();
  await page.getByRole("link", { name: "Root dataset properties" }).click();
  const dataset = inventory.datasets.data[pool.name];
  await expect(page.locator("dl[data-dataset]")).toHaveAttribute(
    "data-guid",
    dataset.guid,
  );
  await expect(page.locator('tr[data-property="mounted"]')).toContainText(
    dataset.mounted ? "yes" : "no",
  );
  await expect(
    page.locator('tr[data-property="compression"] [data-field="source"]'),
  ).toHaveText("Default");
  const gone = await page.request.get(`/datasets/${pool.name}/missing`);
  expect(gone.status()).toBe(404);
});

test("write attempts and cross-origin posts are refused", async ({ page }) => {
  await signIn(page);
  for (const [method, path] of [
    ["POST", "/api/v1/pools"],
    ["PUT", "/api/v1/pools"],
    ["DELETE", "/api/v1/pools"],
    ["POST", "/api/v1/pools/tank/scrub"],
    ["POST", "/api/v1/pools/tank/upgrade"],
    ["PATCH", "/api/v1/datasets/tank"],
    ["POST", "/api/v1/inventory"],
  ]) {
    const response = await page.request.fetch(path, {
      method,
      data: "compression=lz4",
    });
    expect([404, 405], `${method} ${path}`).toContain(response.status());
  }
  for (const path of ["/pools/tank/maintenance", "/maintenance/apply"]) {
    const reply = await page.request.post(path, {
      form: { op: "scrub.start", plan: "test" },
    });
    expect(reply.status()).toBe(403);
  }
  const crossOrigin = await page.request.post("/logout", {
    headers: { Origin: "http://evil.example" },
  });
  expect(crossOrigin.status()).toBe(403);
  expect((await page.request.get("/api/v1/pools")).status()).toBe(200);
});

test("signing out ends the session", async ({ page }) => {
  await signIn(page);
  await page.locator("#user-menu summary").click();
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page).toHaveURL(/\/login$/);
  expect((await page.request.get("/api/v1/pools")).status()).toBe(401);
});

const source = (s) =>
  s.type === "INHERITED"
    ? `Inherited from ${s.data}`
    : s.type[0] + s.type.slice(1).toLowerCase();

test("degraded and nested inventory match the guest", async ({ page }) => {
  const root = step("inventory");
  await signIn(page);
  const listed = Object.values(root.list.pools);
  await expect(page.locator("main tr[data-pool]")).toHaveCount(listed.length);
  for (const pool of listed) {
    const row = page.locator(`tr[data-pool="${pool.name}"]`);
    await expect(row).toHaveAttribute("data-guid", pool.pool_guid);
    await expect(row.locator('[data-field="health"]')).toHaveText(
      pool.properties.health.value,
    );
    for (const field of ["size", "allocated", "free"]) {
      await expect(
        row.locator(`[data-field="${field}_bytes"]`),
      ).toHaveAttribute("data-bytes", pool.properties[field].value);
    }
  }
  const { status, body } = await inventory(page);
  expect(status).toBe(200);
  const mirror = root.status.pools.archive.vdevs.archive.vdevs["mirror-0"];
  expect(mirror.state).toBe("DEGRADED");
  await page.goto("/pools/archive");
  for (const vdev of [mirror, ...Object.values(mirror.vdevs)]) {
    await expect(page.locator(`tr[data-vdev="${vdev.name}"]`)).toContainText(
      vdev.state,
    );
  }
  expect(Object.keys(body.datasets.data).sort()).toEqual(
    Object.keys(root.datasets.datasets).sort(),
  );
  for (const [name, dataset] of Object.entries(root.datasets.datasets)) {
    const ours = body.datasets.data[name];
    expect(ours.guid, name).toBe(dataset.properties.guid.value);
    expect(ours.type, name).toBe(dataset.properties.type.value);
    if (ours.type === "filesystem")
      expect(ours.mounted, name).toBe(
        dataset.properties.mounted.value === "yes",
      );
  }
  for (const [name, dataset] of Object.entries(root.properties.datasets)) {
    const compression = dataset.properties.compression;
    expect(body.properties.data[name].compression.value, name).toBe(
      compression.value,
    );
    await page.goto(`/datasets/${name}`);
    await expect(
      page.locator('tr[data-property="compression"] [data-field="source"]'),
      name,
    ).toHaveText(source(compression.source));
  }
  await page.goto("/datasets/tank/volume");
  await expect(
    page.locator('tr[data-property="volsize"] td').nth(1),
  ).toHaveAttribute(
    "data-bytes",
    root.datasets.datasets["tank/volume"].properties.volsize.value,
  );
});

test("an export made over SSH appears and disappears", async ({ page }) => {
  await signIn(page);
  await page.getByRole("link", { name: "Shares" }).click();
  const main = page.locator("main");
  const rows = main.locator('table[data-section^="shares"] tbody tr');
  const row = rows.filter({ hasText: "/mnt/media" });
  await expect(main.locator("h1")).toHaveText("Shares");
  await expect(row).toHaveCount(0);
  step("share");
  await page.getByRole("link", { name: "Refresh" }).click();
  await expect(row).toContainText("10.20.0.0/24 (read)");
  await expect(row).toContainText("Active until a restart");
  await row.getByRole("link", { name: "tank/media" }).click();
  await expect(main.locator("h1")).toHaveText("tank/media");
  await expect(main).toContainText("10.20.0.0/24 (read)");
  step("unshare");
  await page.getByRole("link", { name: "Refresh" }).click();
  await expect(main).toContainText("This dataset is not shared.");
});

test("external property and snapshot changes appear on refresh", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/datasets/tank/media?tab=snapshots");
  await expect(page.getByText("No snapshots on this dataset.")).toBeVisible();
  await page.goto("/datasets/tank/media");
  const cell = page.locator('tr[data-property="compression"]');
  await expect(cell.locator('[data-field="source"]')).toHaveText(
    "Inherited from tank",
  );
  const root = step("change");
  expect(
    root.properties.datasets["tank/media"].properties.compression.value,
  ).toBe("zstd");
  await page.getByRole("link", { name: "Refresh" }).click();
  await expect(cell).toContainText("zstd");
  await expect(cell.locator('[data-field="source"]')).toHaveText("Local");
  for (const name of [
    "tank/media@external",
    "tank/volume@external",
    "tank@root",
  ]) {
    await page.goto(`/datasets/${name.split("@")[0]}?tab=snapshots`);
    const row = page.locator('table[data-section="snapshots"] tbody tr');
    await expect(row).toHaveCount(1);
    await expect(row.getByRole("link", { name, exact: true })).toBeVisible();
    const seconds = root.snapshots.datasets[name].properties.creation.value;
    await expect(row.locator("time")).toHaveAttribute(
      "datetime",
      new Date(Number(seconds) * 1000).toISOString().replace(".000Z", "Z"),
    );
  }
});

test("a removed selection is explained, not replaced", async ({ page }) => {
  await signIn(page);
  await page.goto("/datasets/tank/media/photos");
  await expect(page.locator("dl[data-dataset]")).toHaveAttribute(
    "data-dataset",
    "tank/media/photos",
  );
  const root = step("remove");
  expect(root.datasets.datasets).not.toHaveProperty("tank/media/photos");
  const response = await page.reload();
  expect(response.status()).toBe(404);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(
    "Dataset not found",
  );
  await expect(page.getByRole("alert")).toContainText(
    "tank/media/photos is not in the current reading",
  );
  await expect(page.locator("dl[data-dataset]")).toHaveCount(0);
  await expect(page.locator('nav [aria-current="page"]')).toHaveCount(0);
});

test("denied access keeps the last reading, marked stale", async ({ page }) => {
  await signIn(page);
  await expect(page.locator('table[data-stale="false"] tbody tr')).toHaveCount(
    2,
  );
  step("deny");
  await page.reload();
  // Every section that could not be read has its own note.
  const pools = page
    .getByRole("alert")
    .filter({ hasText: "Could not read pools: denied." });
  await expect(pools).toContainText("Showing the last successful reading from");
  await expect(page.locator('table[data-stale="true"] tbody tr')).toHaveCount(
    2,
  );
  await expect(page.locator('[data-check="stale"]').first()).toContainText(
    "cannot open /dev/zfs",
  );
  const { status, body } = await inventory(page);
  expect(status).toBe(502);
  expect(body.pools.error).toBe("denied");
  expect(body.pools.stale.data.map((p) => p.name).sort()).toEqual([
    "archive",
    "tank",
  ]);
  step("allow");
  await page.reload();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(page.locator('table[data-stale="false"] tbody tr')).toHaveCount(
    2,
  );
});

test("only a visible panel sends keepalives", async ({ page }) => {
  await page.clock.install();
  let requests = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/keepalive")) requests++;
  });
  await signIn(page);
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  await expect(page.locator("#panel-journal")).toContainText(
    "cannot read the system journal",
  );
  await page.locator("#panel-toggle").click();
  await page.clock.fastForward("05:01");
  await expect.poll(() => requests).toBe(1);
  await page.evaluate(() =>
    Object.defineProperty(document, "visibilityState", { value: "hidden" }),
  );
  await page.clock.fastForward("05:01");
  await page.evaluate(() => fetch("/static/tasks.js").then((r) => r.status));
  expect(requests).toBe(1);
});

// Two dashboards during the throttled scrub against the guest's own block devices.
async function checkHostLoad(page, other, reading) {
  // Physical disks from /sys/block that are not removable.
  const block = new Set(
    reading.block
      .trim()
      .split("\n")
      .map((line) => line.split(" "))
      .filter(
        ([, removable, hardware]) => removable === "0" && hardware === "1",
      )
      .map(([name]) => name),
  );
  const busy = reading.diskstats
    .trim()
    .split("\n")
    .map((line) => line.trim().split(/\s+/))
    .filter((f) => block.has(f[2]) && Number(f[5]) + Number(f[9]) > 0)
    .map((f) => f[2]);
  for (const client of [page, other]) {
    await client.goto("/");
    const load = client.getByRole("region", { name: "Host load" });
    await expect(load).toHaveAttribute("data-stale", "false");
    await expect(load.locator("[data-metrics-status]")).toHaveText(
      /^Measured since .+, \d\d:\d\d\.$/,
    );
    await expect(load.locator("[data-charts]")).not.toContainText(
      "unavailable",
    );
    for (const series of ["cpu", "arc", "other", "disk_read"]) {
      await expect(load.locator(`[data-series="${series}"]`)).not.toHaveText(
        "no data",
        { timeout: 10000 },
      );
    }
    await load.getByRole("button", { name: /interfaces?$/ }).click();
    const devices = load.locator("tr[data-device]");
    await expect(devices).not.toHaveCount(0);
    await expect(load.locator('[data-device="lo"]')).toHaveCount(0);
    await load.getByRole("button", { name: /interfaces?$/ }).click();
    await load.getByRole("button", { name: /disks?$/ }).click();
    const shown = await devices.evaluateAll((all) =>
      all.map((row) => row.dataset.device),
    );
    expect(shown.sort()).toEqual(busy.sort());
  }
  // The scrub reads the pool disks; a measured rate appears after two samples.
  const vdb = page.locator('tr[data-device="vdb"] td').first();
  await expect(vdb).not.toHaveText("no data", { timeout: 10000 });
  await expect(vdb).not.toHaveText("0 B/s", { timeout: 10000 });
}

// zino status and tasks as alice while serve was stopped, and as root.
function checkStatusCommands(reading, id) {
  const { status, tasks, root, unchanged } = reading.cli;
  expect(unchanged).toBe(true);
  expect(status.err).toBe("");
  expect(status.exit).toBe(0);
  expect(status.out).toMatch(/^OpenZFS tools {3}zfs-\d/m);
  for (const [name, pool] of Object.entries(reading.cli.root_list.pools)) {
    const p = pool.properties;
    const record = status.out.split(`\n${name}\n`)[1].split("\n\n")[0];
    expect(record).toContain(`  guid       ${p.guid.value}\n`);
    expect(record).toContain(`  health     ${p.health.value}\n`);
    expect(record).toContain(`(${p.size.value} bytes)`);
    // A running scrub records progress on each sync, moving allocation slightly.
    for (const field of ["allocated", "free"]) {
      const shown = Number(
        record.match(new RegExp(`${field} .*\\((\\d+) bytes\\)`))[1],
      );
      expect(Math.abs(shown - Number(p[field].value))).toBeLessThan(1 << 20);
    }
  }
  expect(tasks.exit).toBe(0);
  expect(tasks.out).toContain(`\n${id}\n`);
  expect(tasks.out).toContain("  origin     external\n");
  expect(tasks.err).toContain("journal history unavailable");
  expect(root.exit).toBe(1);
  expect(root.out).toBe("");
  expect(root.err).toContain("refusing to run as root");
}

// The CLI and the guest agree on the paused scrub; interrupting follow leaves it paused.
function checkFollowCommands(reading, id, scan) {
  const { tasks, follow, unchanged } = reading.cli;
  expect(unchanged).toBe(true);
  for (const run of [tasks, follow]) {
    expect(run.exit).toBe(0);
    expect(run.out).toContain(`\n${id}\n`);
    expect(run.out).toContain("  state      paused\n");
    expect(run.out).toContain(`; ${scan.issued} of ${scan.to_examine} bytes)`);
    expect(run.out).not.toContain("completed");
  }
  expect(scan.state).toBe("SCANNING");
  expect(scan.scrub_pause).not.toBe("0");
  expect(id.endsWith(`-${scan.start_time}`)).toBe(true);
}

async function checkScrub(page, id, state) {
  const row = page.locator("[data-task]");
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  await expect(row).toHaveCount(1, { timeout: 20000 });
  await expect(row).toHaveAttribute("data-task", id, { timeout: 15000 });
  await expect(row).toHaveAttribute("data-state", state, { timeout: 15000 });
  await expect(row.locator('[data-field="target"]')).toHaveText("tank");
  await expect(row.locator('[data-field="actor"]')).toHaveCount(0);
  return row;
}

test("two clients rediscover the same SSH scrub after SIGTERM", async ({
  browser,
  page,
}) => {
  test.setTimeout(240000);
  let other = await browser.newPage();
  // serve checks one password at a time and refuses a parallel attempt.
  await signIn(page);
  await signIn(other);
  const denied = await page.request.get("/api/v1/history");
  const history = (await denied.json()).history;
  const scrubbing = step("scrub");
  const root = scrubbing.tasks.pools.tank;
  const scan = root.scan_stats;
  expect(scan.function).toBe("SCRUB");
  expect(scan.state).toBe("SCANNING");
  const id = `scrub-${root.pool_guid}-${scan.start_time}`;
  for (const client of [page, other]) {
    const row = await checkScrub(client, id, "running");
    await expect(row.locator('[data-field="origin"]')).toHaveText("External");
  }
  await checkHostLoad(page, other, scrubbing);
  await other.close();
  const before = await tasks(page);
  const restarted = step("restart");
  checkStatusCommands(restarted, id);
  const after = restarted.tasks.pools.tank.scan_stats;
  expect(after.start_time).toBe(scan.start_time);
  expect(after.state).toBe("SCANNING");
  expect(after.scrub_pause).toBe("0");
  expect(Number(after.issued)).toBeGreaterThanOrEqual(
    before.tasks[0].done_bytes,
  );
  expect((await page.request.get("/api/v1/tasks")).status()).toBe(401);
  other = await browser.newPage();
  await signIn(page);
  await signIn(other);
  for (const client of [page, other]) {
    await checkScrub(client, id, "running");
    const current = await tasks(client);
    expect(current.epoch).not.toBe(before.epoch);
    expect(current.tasks).toHaveLength(1);
    expect(current.tasks[0].id).toBe(id);
    expect(current.tasks[0].done_bytes).toBeGreaterThanOrEqual(
      before.tasks[0].done_bytes,
    );
  }
  await other.close();
  await expect
    .poll(async () => (await tasks(page)).tasks[0].done_bytes, {
      timeout: 15000,
    })
    .toBeGreaterThan(before.tasks[0].done_bytes);
  expect(history).toEqual({ error: "denied" });
  await expect(page.locator("#panel-journal")).toContainText(
    "cannot read the system journal",
  );
  const pausedReading = step("pause");
  const paused = pausedReading.tasks.pools.tank.scan_stats;
  checkFollowCommands(pausedReading, id, paused);
  await expect(page.locator("[data-task]")).toHaveAttribute(
    "data-state",
    "paused",
    { timeout: 15000 },
  );
  await expect(await checkScrub(page, id, "paused")).toBeVisible();
  const frozen = (await tasks(page)).tasks[0];
  expect(String(frozen.done_bytes)).toBe(paused.issued);
  expect(String(frozen.total_bytes)).toBe(paused.to_examine);
  step("resume");
  await checkScrub(page, id, "running");
});

test("the journal group unlocks history and an active unit is identified", async ({
  page,
}) => {
  step("journal");
  await signIn(page);
  const root = step("unit").tasks.pools.tank;
  const id = `scrub-${root.pool_guid}-${root.scan_stats.start_time}`;
  const row = page.locator(`[data-task="${id}"]`);
  await expect(row.locator('[data-field="origin"]')).toHaveText(
    "zfs-scrub@tank.service",
    { timeout: 15000 },
  );
  // Earlier events load once per page, here before the unit started.
  await page.reload();
  const inline = page.locator("#task-list");
  // The start of the listed scrub is no line of its own.
  await expect(inline).toContainText("class=scrub_resume");
  await expect(inline).toContainText("zfs-scrub@tank.service");
  await page.getByRole("link", { name: "Full history" }).click();
  await expect(page.locator("[data-history]")).toContainText(
    "class=scrub_resume",
  );
  await expect(page.locator("[data-history]")).toContainText(
    "zfs-scrub@tank.service",
  );
  const history = (await (await page.request.get("/api/v1/history")).json())
    .history;
  expect(
    history.data.some((e) => e.class === "scrub_resume" && e.pool === "tank"),
  ).toBe(true);
});

test("a restarted server names the unit of a scrub that has ended", async ({
  page,
}) => {
  const root = step("unit-ended").tasks.pools.archive;
  expect(root.scan_stats.state).toBe("FINISHED");
  await signIn(page);
  const id = `scrub-${root.pool_guid}-${root.scan_stats.start_time}`;
  await expect(
    page.locator(`[data-task="${id}"] [data-field="origin"]`),
  ).toHaveText("zfs-scrub@archive.service");
});

test("a host without pools shows a valid empty state", async ({ page }) => {
  await signIn(page);
  const root = step("empty");
  expect(root.list).toBeNull();
  expect(root.status.pools).toEqual({});
  await page.reload();
  await expect(page.getByText("No imported pools.")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(page.locator("main tr[data-pool]")).toHaveCount(0);
  const { status, body } = await inventory(page);
  expect(status).toBe(200);
  expect(body.pools.data).toEqual([]);
  expect(body.datasets.data).toEqual({});
});
