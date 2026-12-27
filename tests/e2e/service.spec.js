// `serve` run by systemd: the port, the saved history and the address of a proxy.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

test.describe.configure({ mode: "serial" });

let page;

test.beforeAll(async ({ browser }) => {
  page = await browser.newPage();
  await signIn(page);
});

async function history() {
  const reply = await page.request.get("/api/v1/metrics/history/hour");
  expect(reply.status()).toBe(200);
  const { since, series } = await reply.json();
  return { since, arc: series.arc?.average ?? [] };
}

test("the sandbox hides nothing about the module", async () => {
  await page.goto("/host");
  const row = page.locator('[data-parameter="zfs_txg_timeout"]').last();
  await expect(row).toContainText("9");
  await expect(row).toContainText("zfs.conf");
  await expect(row).toContainText("seconds worth of delta per txg");
  await expect(page.locator("main").getByRole("alert")).toHaveCount(0);
});

test("the sandbox hides no schedule", async () => {
  await page.goto("/schedules");
  await expect(page.locator("h1")).toHaveText("Schedules");
  const row = (source) => page.locator(`[data-schedule="${source}"]`).first();
  await expect(row("/etc/cron.d/zfsutils-linux")).toContainText("tank");
  const timer = row("zfs-scrub-monthly@tank.timer");
  await expect(timer).toContainText("not run yet");
  await expect(timer.locator("time")).toHaveCount(1);
  await expect(page.locator("main").getByRole("alert")).toHaveCount(0);
});

test("a file is restored only with a grant for it", async () => {
  const preview = async () => {
    await page.goto("/snapshots/tank/media@saved");
    await page.locator("#restore summary").click();
    await page.getByLabel("File path").fill("closed/report");
    await page.getByLabel("New filename").fill("restored");
    await page.getByRole("button", { name: "Preview file restore" }).click();
  };
  await preview();
  await expect(page.getByRole("alert")).toContainText("needs `--restore`");
  step("grant-restore");
  await preview();
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1").last()).toContainText("Done: restore");
  const { cli } = step("restored");
  expect(cli.text).toBe("saved\n");
  expect(cli.sudo.exit).toBe(2);
});

test("a restart keeps the port, every request and the history", async () => {
  test.setTimeout(120_000);
  const { since } = await history();
  const { cli } = step("restart");
  expect(cli.requests).toBeGreaterThan(3);
  expect(cli.lost).toEqual([]);
  expect(cli.tries).toBeGreaterThan(100);
  expect(cli.taken).toBe(0);
  await signIn(page);
  expect((await history()).since).toBe(since);
});

test("a downtime is a gap in the charts", async () => {
  test.setTimeout(180_000);
  const { since } = await history();
  step("pause");
  await signIn(page);
  await expect
    .poll(async () => (await history()).arc.at(-1), { timeout: 40_000 })
    .not.toBeNull();
  const after = await history();
  expect(after.since).toBe(since);
  const first = after.arc.findIndex((value) => value !== null);
  expect(after.arc.slice(first)).toContain(null);
});

test("a killed service starts again with the last saved history", async () => {
  const { since } = await history();
  expect(step("kill").cli.same_file).toBe(true);
  await signIn(page);
  expect((await history()).since).toBe(since);
});

test("a full disk costs only the history", async () => {
  const { left, log } = step("full").cli;
  expect(left).toEqual(["other"]);
  expect(log).toContain("cannot save the metric history");
  await signIn(page);
  await expect(page.locator('tr[data-pool="tank"]')).toBeVisible();
});

test("a damaged file is logged and replaced", async () => {
  const { since } = await history();
  expect(step("damage").cli.log).toContain("starting with an empty metric");
  await signIn(page);
  await expect.poll(async () => (await history()).since).toBeGreaterThan(since);
});

test("one external address works through HTTPS", async () => {
  expect(step("proxy").cli).toEqual({
    refused: "403",
    login: "303",
    page: "200",
    events: "200",
    event: true,
    other: "421",
    forwarded: "421",
    plain: "421",
    secure: true,
    logout: "303",
    after: "303",
  });
  // The tunnel still works beside it.
  await page.goto("/pools/tank");
  await expect(page).toHaveURL(/\/pools\/tank$/);
});

test("a socket for the network is refused", async () => {
  const { answer, log } = step("outside").cli;
  expect(answer).toBe("000");
  expect(log).toContain("is reachable from the network");
  await signIn(page);
});

test("a missing helper is a unit to start", async () => {
  step("helper-stop");
  await page.goto("/pools/tank");
  await page
    .locator("main")
    .getByRole("button", { name: "Start scrub" })
    .click();
  const alert = page.getByRole("alert");
  await expect(alert).toContainText("`systemctl start zino-helper`");
  await expect(alert).not.toContainText("sudo");
});
