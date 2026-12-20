const { defineConfig } = require("@playwright/test");

// No traces, videos or screenshots: they would hold passwords and tokens.
module.exports = defineConfig({
  testDir: __dirname,
  testMatch: "lab.spec.js",
  outputDir: `${process.env.OIDC_WORK}/playwright`,
  reporter: "line",
  workers: 1,
  timeout: 240_000,
  use: {
    baseURL: process.env.OIDC_URL,
    browserName: "chromium",
    headless: true,
    trace: "off",
    video: "off",
    screenshot: "off",
  },
});
