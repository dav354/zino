const { defineConfig } = require("@playwright/test");

// Only the Debian harness supplies an independent pool reading.
const guest = Boolean(process.env.ZFSUI_REFERENCE);
const demoURL = "http://127.0.0.1:18082";

module.exports = defineConfig({
  testDir: __dirname,
  testMatch: guest ? `${process.env.ZFSUI_SCENARIO}.spec.js` : "demo.spec.js",
  outputDir: process.env.ZFSUI_OUTPUT || "../../target/playwright",
  webServer: guest
    ? undefined
    : {
        command: "../../target/debug/zfsui demo --port 18082",
        url: demoURL,
        reuseExistingServer: false,
      },
  reporter: "line",
  workers: 1,
  timeout: 60_000,
  use: {
    baseURL: guest ? process.env.ZFSUI_URL : demoURL,
    browserName: "chromium",
    headless: true,
  },
});
