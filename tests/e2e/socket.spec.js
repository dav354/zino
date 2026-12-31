// `serve` by hand: its private socket, the printed tunnel and a second account.
const { test, expect } = require("@playwright/test");
const { previewSnapshot, signIn, step } = require("./guest");

test.describe.configure({ mode: "serial" });

let page;

test.beforeAll(async ({ browser }) => {
  page = await browser.newPage();
});

test("it listens only on a socket of its account and says how to get there", () => {
  const { cli } = step("facts");
  expect(cli.path).toMatch(/^\/run\/user\/\d+\/zino\.sock$/);
  expect(cli.modes).toEqual(["0o700", "0o600"]);
  expect(cli.owners).toEqual([true]);
  expect(cli.ports).toBe(0);
  expect(cli.printed).toBe(`ssh -L 8080:${cli.path} alice@zino-lab`);
  expect(cli.log).toContain("http://localhost:8080\n");
  expect(cli.log).not.toContain("Risk");
});

test("without a login the start fails and names --port", () => {
  const { absent } = step("facts").cli;
  expect(absent.exit).toBe(1);
  expect(absent.out).toBe("");
  expect(absent.err).toMatch(/\/run\/user\/\d+ does not exist/);
  expect(absent.err).toContain("--port");
});

test("another account cannot connect, whatever the permissions say", () => {
  const { cli } = step("others");
  const answer = ["200", 0];
  // curl: 7 is no connection, 52 one that is closed without an answer.
  expect(cli.closed).toEqual({ alice: answer, root: answer, bob: ["000", 7] });
  expect(cli.opened.alice).toEqual(answer);
  expect(cli.opened.root).toEqual(answer);
  expect(cli.opened.bob[0]).toBe("000");
  expect([52, 55, 56]).toContain(cli.opened.bob[1]);
  expect(cli.log).toContain(`refused a connection of user ID ${cli.bob}\n`);
});

test("a second start names the first, which goes on", () => {
  const { cli } = step("second");
  expect(cli.second.exit).toBe(1);
  expect(cli.second.err).toContain(`process ${cli.pid} already listens on`);
  expect(cli.answer).toEqual(["200", 0]);
});

test("sign-in, live updates and changes work through the printed tunnel", async () => {
  await signIn(page);
  const running = page.locator('[data-task][data-state="running"]');
  await expect(running).toHaveCount(0);
  // The page is not loaded again, so only the stream can tell.
  step("scrub");
  await expect(running).toHaveCount(1, { timeout: 30_000 });
  step("scrub-stop");
  await expect(running).toHaveCount(0, { timeout: 30_000 });
  await previewSnapshot(page, "tank/media", "tunnel", false);
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.locator("h1").last()).toContainText("Done:");
  const names = Object.keys(step("observe").snapshots.datasets);
  expect(names).toContain("tank/media@tunnel");
});

test("the socket of a killed one is replaced and the tunnel goes on", async () => {
  const { cli } = step("kill");
  expect(cli.left).toBe(true);
  expect(cli.refused).toEqual(["000", 7]);
  expect(cli.answer).toEqual(["200", 0]);
  await signIn(page);
});

test("what is foreign in the directory stays and stops the start", async () => {
  const { cli } = step("unsafe");
  expect(cli.gone).toBe(true);
  expect(cli.taken).toContain("Permission denied");
  for (const { exit } of [cli.foreign, cli.link, cli.owner])
    expect(exit).toBe(1);
  expect(cli.foreign.err).toContain("is not a socket of this account");
  expect(cli.link.err).toContain("is not a socket of this account");
  expect(cli.stays).toBe(true);
  expect(cli.owner.err).toContain("belongs to another account");
  await signIn(page);
});

test("--port listens on loopback and names the risk", () => {
  const { cli } = step("port");
  expect(cli.log).toContain("Listen     http://127.0.0.1:18090\n");
  expect(cli.log).toContain("Risk       other accounts of this host");
  expect(cli.exit).toBe(0);
});
