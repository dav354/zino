// Started by `tests/vm/capture.sh e2e` against zfsui running in a Debian guest.
const { defineConfig } = require("@playwright/test");

module.exports = defineConfig({
  testDir: __dirname,
  outputDir: process.env.ZFSUI_OUTPUT,
  reporter: "line",
  workers: 1,
  timeout: 60_000,
  use: {
    baseURL: process.env.ZFSUI_URL,
    browserName: "chromium",
    headless: true,
  },
});
