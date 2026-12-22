// Healthy pool summary and access contract, checked against an independent guest reading.
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const { test, expect } = require("@playwright/test");
const { background } = require("./display");
const { destructive } = require("./destructive");
const { encryption } = require("./keys");

const user = process.env.ZFSUI_USER;
const password = process.env.ZFSUI_PASSWORD;

// `zpool list -jp` run as root in the guest; byte counts stay decimal strings.
const reference = JSON.parse(
  fs.readFileSync(process.env.ZFSUI_REFERENCE, "utf8"),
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
  await page.getByLabel(/Password for/).fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).toHaveURL(/\/$/);
}

test.describe.configure({ mode: "serial" });

test("the guest reports one healthy pool", () => {
  expect(pools).toHaveLength(1);
  expect(pools[0]).toMatchObject({ name: "tank", health: "ONLINE" });
});

test("anonymous visitors see only the sign-in form", async ({ page }) => {
  await page.goto("/");
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByLabel(`Password for ${user}`)).toBeVisible();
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

test("a wrong password is refused without a session", async ({ page }) => {
  await page.goto("/login");
  await page.getByLabel(/Password for/).fill(`not-${password}`);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("alert")).toHaveText("Sign-in failed.");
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
  await expect(page.getByRole("button")).toHaveText([
    "Sign out",
    "Tasks",
    "History",
    "Collapse",
  ]);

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
  const theme = page.getByRole("combobox", { name: "Theme" });
  await expect(theme.locator("option")).toHaveCount(17);
  await theme.selectOption("gruvbox-dark");
  await page
    .getByRole("combobox", { name: "Density" })
    .selectOption("comfortable");
  await page.getByRole("link", { name: pools[0].name }).first().click();
  await expect(page.locator("html")).toHaveAttribute(
    "data-theme",
    "gruvbox-dark",
  );
  await expect(page.locator("html")).toHaveAttribute(
    "data-density",
    "comfortable",
  );
  expect(await background(page)).toBe("rgb(40, 40, 40)");
  await expect(page.locator("form")).toHaveCount(1);
  await expect(page.getByRole("button")).toHaveText([
    "Sign out",
    "Tasks",
    "History",
    "Collapse",
  ]);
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
  expect(body.source).toBe("live");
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
  await expect(page.locator(`dl[data-guid="${pool.guid}"]`)).toBeVisible();
  for (const vdev of Object.values(inventory.topology.data[pool.name].vdevs)) {
    await expect(page.locator(`tr[data-vdev="${vdev.name}"]`)).toContainText(
      vdev.state,
    );
  }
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
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page).toHaveURL(/\/login$/);
  expect((await page.request.get("/api/v1/pools")).status()).toBe(401);
});

// Ask the guest harness for one fixed step; it answers with root readings.
function step(name) {
  const script =
    'printf "%s\\n" "$1" >"$2.in" && IFS= read -r line <"$2.out" && printf "%s" "$line"';
  const out = execFileSync(
    "bash",
    ["-c", script, "step", name, process.env.ZFSUI_CONTROL],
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

test("external property and snapshot changes appear on refresh", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/datasets/tank/media");
  const cell = page.locator('tr[data-property="compression"]');
  await expect(cell.locator('[data-field="source"]')).toHaveText(
    "Inherited from tank",
  );
  await expect(page.getByText("No snapshots on this dataset.")).toBeVisible();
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
    if (name !== "tank/media@external")
      await page.goto(`/datasets/${name.split("@")[0]}`);
    const row = page.locator('table[data-section="snapshots"] tbody tr');
    await expect(row).toHaveCount(1);
    await expect(row.locator("td").first()).toHaveText(name);
    const seconds = root.snapshots.datasets[name].properties.creation.value;
    await expect(row.locator("time")).toHaveText(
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
  await expect(page.getByRole("alert")).toContainText(
    "Could not read pools: denied.",
  );
  await expect(page.getByRole("alert")).toContainText(
    "Showing the last successful reading from",
  );
  await expect(page.locator('table[data-stale="true"] tbody tr')).toHaveCount(
    2,
  );
  await expect(page.locator('dd[data-state="stale"]').first()).toContainText(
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
  await page.getByRole("button", { name: "History" }).click();
  await expect(page.locator("#panel-history")).toContainText(
    "cannot read the system journal",
  );
  await page.getByRole("button", { name: "Collapse" }).click();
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
  // Whole devices from /sys/block that are not removable.
  const block = new Set(
    reading.block
      .trim()
      .split("\n")
      .map((line) => line.split(" "))
      .filter(([, removable]) => removable === "0")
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
    await expect(load.locator("[data-metrics-status]")).toContainText(
      "Sampled ",
    );
    for (const label of ["ARC", "CPU busy", "CPU pressure", "I/O pressure"]) {
      await expect(
        load.locator(`dd[data-metric="${label}"]`),
      ).not.toContainText("unavailable");
    }
    await expect(load.locator('tr[data-name="lo"]')).toHaveCount(0);
    await expect(
      load.locator("[data-metrics-network] tbody tr"),
    ).not.toHaveCount(0);
    const shown = await load
      .locator("[data-metrics-disks] tbody tr")
      .evaluateAll((rows) => rows.map((r) => r.dataset.name));
    expect(shown.sort()).toEqual(busy.sort());
  }
  // The scrub reads the pool disks; a measured rate appears after two samples.
  const vdb = page
    .locator('[data-metrics-disks] tr[data-name="vdb"] td')
    .nth(1);
  await expect(vdb).not.toHaveText("unknown", { timeout: 10000 });
  await expect(vdb).not.toHaveText("0 B/s", { timeout: 10000 });
}

// zfsui status and tasks as alice while serve was stopped, and as root.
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

async function tasks(page) {
  const response = await page.request.get("/api/v1/tasks");
  expect(response.status()).toBe(200);
  const body = await response.json();
  expect(body.error).toBeNull();
  return body;
}

async function checkScrub(page, id, state) {
  const row = page.locator("[data-task]");
  await expect(page.locator("[data-stream]")).toHaveText("Live.");
  await expect(row).toHaveCount(1, { timeout: 20000 });
  await expect(row).toHaveAttribute("data-task", id, { timeout: 15000 });
  await expect(row).toHaveAttribute("data-state", state, { timeout: 15000 });
  await expect(row.locator('[data-field="target"]')).toHaveText("tank");
  await expect(row.locator('[data-field="actor"]')).toHaveText("unknown");
  return row;
}

test("two clients rediscover the same SSH scrub after SIGTERM", async ({
  browser,
  page,
}) => {
  test.setTimeout(240000);
  let other = await browser.newPage();
  // serve refuses a second sign-in while PAM checks the first.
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
  await page.getByRole("button", { name: "History" }).click();
  await expect(page.locator("#panel-history")).toContainText(
    "cannot read the system journal",
  );
  const pausedReading = step("pause");
  const paused = pausedReading.tasks.pools.tank.scan_stats;
  checkFollowCommands(pausedReading, id, paused);
  await expect(page.locator("[data-task]")).toBeHidden();
  await expect(page.locator("[data-task]")).toHaveAttribute(
    "data-state",
    "paused",
    { timeout: 15000 },
  );
  await page.getByRole("button", { name: "Tasks" }).click();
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
  await page.getByRole("button", { name: "History" }).click();
  const inline = page.locator("#panel-history table");
  await expect(inline).toContainText("class=scrub_start");
  await expect(inline).toContainText("zfs-scrub@tank.service");
  await page.getByRole("link", { name: "Full history" }).click();
  await expect(page.locator("[data-history]")).toContainText(
    "class=scrub_start",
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

async function review(page, from, label, command) {
  await from.getByRole("button", { name: label, exact: true }).click();
  await expect(page.locator("h1")).toHaveText(`Review: ${label}`);
  await expect(page.locator("[data-command]")).toHaveText(
    `/usr/sbin/zpool ${command} -- tank`,
  );
}

async function apply(page, label) {
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1")).toHaveText(`Done: ${label}`);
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
  await expect(page.locator("header .mode")).toHaveText("scrub and TRIM");
  await review(page, page.locator("main"), "Start scrub", "scrub");
  const started = await apply(page, "Start scrub");
  const id = `scrub-${pool.pool_guid}-${started.scan_stats.start_time}`;
  checkScan(started, "running", id);
  const row = page.locator(`[data-task="${id}"]`);
  await expect(page.locator('[data-task][data-state="running"]')).toHaveCount(
    1,
  );
  await expect(row.locator('[data-field="origin"]')).toHaveText("External");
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
  await expect(page.getByRole("alert")).toContainText("sudo zfsui helper");
  await expect(page.getByRole("button", { name: "Apply" })).toHaveCount(0);
  expect((await inventory(page)).status).toBe(200);
  expect((await tasks(page)).tasks).not.toHaveLength(0);
});

// Same rule as the server: UTC with second precision.
const utc = (seconds) =>
  new Date(Number(seconds) * 1000).toISOString().replace(".000Z", "Z");

async function previewSnapshot(page, name, recursive) {
  const form = page.locator('[data-form="snapshot"]');
  await form.locator('input[name="name"]').fill(name);
  if (recursive) await form.locator('input[name="recursive"]').check();
  await form.getByRole("button", { name: "Preview snapshot" }).click();
}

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
  const { cli } = step("datasets");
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

  await destructive(page, step);
  const scripted = await browser.newPage();
  await signIn(scripted);
  await encryption(page, scripted, step);
  await scripted.close();

  await interruptedWrites(page);

  // A rename does not carry the grant, and a new dataset does not inherit it.
  step("replace-root");
  await page.goto("/datasets/tank/media");
  await expect(access).toContainText("renamed, replaced or removed");
  await expect(page.locator("[data-form]")).toHaveCount(0);
  step("datasets-stop");
  await page.close();
});

// A native write outlives its helper and keeps the next helper from writing (ADR 0035).
async function interruptedWrites(page) {
  const problem = page.locator("[data-reason]");
  const photos = "tank/media/photos";
  const apply = page.getByRole("button", { name: "Apply" });
  step("slow-setup");
  for (const way of ["ctrl-c", "close", "kill"]) {
    await page.goto(`/datasets/${photos}`);
    await previewSnapshot(page, `slow-${way}`, false);
    await expect(apply).toBeVisible();
    const answered = page.waitForResponse("**/changes/apply");
    await apply.click({ noWaitAfter: true });
    step(`slow-${way}`);
    await answered;
    await expect(problem).toHaveAttribute("data-reason", "unknown_outcome");

    // Planning only reads, so it works while the write is still running.
    await page.goto(`/datasets/${photos}`);
    await previewSnapshot(page, "second", false);
    await apply.click();
    await expect(problem).toHaveAttribute("data-reason", "busy");

    const { datasets } = step("slow-release").snapshots;
    expect(datasets).toHaveProperty([`${photos}@slow-${way}`]);
    expect(datasets).not.toHaveProperty([`${photos}@second`]);
  }
  step("slow-end");
}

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
