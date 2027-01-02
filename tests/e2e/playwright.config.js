const path = require("node:path");
const { defineConfig } = require("@playwright/test");

// The Debian harness supplies an independent pool reading; without it, tests use the invented NAS.
const guest = Boolean(process.env.ZINO_REFERENCE);
// Shards run side by side, each with its own NAS.
const port = process.env.ZINO_NAS_PORT || "18082";
const nasURL = `http://127.0.0.1:${port}`;
// A second NAS with long device names and many disks, for disks.spec.js.
const drivesPort = Number(port) + 1000;
// A third one signs in like the installed service, for roles.spec.js.
const servicePort = Number(port) + 2000;
// A fourth one misses two pools, for missing.spec.js.
const missingPort = Number(port) + 3000;
// A fifth one knows only providers, none of which answers, for providers.spec.js.
const providersPort = Number(port) + 4000;
const nas = (port, more = "") => ({
  command: `../../target/debug/examples/nas ${port} ${more}`,
  url: `http://127.0.0.1:${port}/login`,
  reuseExistingServer: false,
});
const outputDir = path.resolve(
  __dirname,
  process.env.ZINO_OUTPUT || "../../target/playwright",
);

module.exports = defineConfig({
  testDir: __dirname,
  // Files run by name on one NAS. Only workflow.spec.js changes its pools, so it comes last.
  testMatch: guest
    ? path.join(__dirname, `${process.env.ZINO_SCENARIO}.spec.js`)
    : "workspace/*.spec.js",
  outputDir,
  globalSetup: guest ? undefined : "./sign-in.js",
  webServer: guest
    ? undefined
    : [
        nas(port),
        nas(drivesPort, "drives"),
        nas(servicePort, "service"),
        nas(missingPort, "missing"),
        nas(providersPort, "providers"),
      ],
  reporter: "line",
  workers: 1,
  timeout: 60_000,
  use: {
    // Name the step that hangs instead of waiting for the whole test.
    actionTimeout: guest ? 0 : 10_000,
    baseURL: guest ? process.env.ZINO_URL : nasURL,
    // Beside the output directory, which each run empties.
    storageState: guest ? undefined : `${outputDir}-session.json`,
    browserName: "chromium",
    headless: true,
  },
  projects: [
    {},
    // Only on request. The reference images are Chromium's.
    {
      name: "firefox",
      default: false,
      ignoreSnapshots: true,
      use: { browserName: "firefox" },
    },
  ],
});
