// `zino support` in a terminal of the guest, on a host that works and on one that does not.
const { test, expect } = require("@playwright/test");
const { step } = require("./guest");

test.describe.configure({ mode: "serial" });

const names = [
  "tank",
  "media",
  "secret-plans",
  "before-the-move",
  "alice",
  "bob",
  "zino-lab",
  "zino-tank",
];

function expectNameless(text) {
  const words = text.split(/[^\w-]+/);
  for (const name of names) expect(words, name).not.toContain(name);
}

test("the account of the service reports without names", async () => {
  const { cli } = step("healthy");
  expect(cli.unchanged).toBe(true);
  const { exit, out, err } = cli.report;
  expect(exit).toBe(0);
  expect(err).toContain("Read it before you show the report");
  expectNameless(out);
  expect(out).toMatch(/OpenZFS module\s+zfs-kmod-\d/);
  expect(out).toMatch(/zino-helper\.service\s+loaded active running/);
  expect(out).toContain("HELPER_OPTIONS  --datasets pool1/data");
  expect(out).toMatch(/pool1 {2}ONLINE, /);
  expect(out).toMatch(/\d+ filesystems, .* \d+ snapshots?\n/);
  // From the journal of a real service.
  expect(out).toMatch(/Z {2}Datasets {3}pool1\/data\d+ and descendants/);
  expect(out).not.toContain("Not read");
});

test("names stay on request, and others learn what they lack", async () => {
  const { cli } = step("healthy");
  expect(cli.names.out).toContain("--datasets tank/media");
  expect(cli.names.out).not.toContain("Log of Zino");
  expect(cli.names.err).toBe("");
  expect(cli.alice.exit).toBe(0);
  expectNameless(cli.alice.out);
  expect(cli.alice.out).toContain("As root: runuser -u zino -- zino support");
  expect(cli.alice.out).toMatch(/pool1 {2}ONLINE, /);
  expect(cli.root.exit).toBe(1);
  expect(cli.root.err).toContain("runuser -u zino -- zino support");
  expect(cli.root.out).toBe("");
});

test("a refused option is in the report with its consequence", async () => {
  const { out } = step("refused").cli.report;
  expectNameless(out);
  expect(out).toMatch(
    /zino-helper\.service\s+loaded failed failed.*exit-code 2/,
  );
  expect(out).toMatch(/HELPER_OPTIONS {2}--datasets pool1\/data\d+ --share\n/);
  expect(out).toContain("helper takes [--user NAME]");
  expect(out).not.toContain("Usage:");
});

test("without the ZFS module everything else is still there", async () => {
  const { exit, out } = step("unloaded").cli.report;
  expect(exit).toBe(0);
  expect(out).toMatch(/Pools\n {2}Not read: /);
  expect(out).toMatch(/Datasets\n {2}Not read: /);
  expect(out).toMatch(/systemd\s+systemd \d+/);
  expect(out).toContain("Log of Zino");
  expectNameless(out);
});
