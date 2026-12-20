// Delegated login against a local Keycloak. Every case asserts what the
// test-only client grants; none reaches zfsui or host data.
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const { test, expect } = require("@playwright/test");

const work = process.env.OIDC_WORK;
const password = (user) =>
  fs.readFileSync(`${work}/${user}.password`, "utf8").trim();
const provider = (action) =>
  execFileSync("bash", [process.env.OIDC_PROVIDER, action, work], {
    stdio: "ignore",
  });

async function signIn(page, user, fault) {
  await page.goto(fault ? `/login?fault=${fault}` : "/login");
  // A provider session from an earlier login skips the form.
  if (await page.locator("#username").count()) {
    await page.fill("#username", user);
    await page.fill("#password", password(user));
    await page.click("#kc-login");
  }
  await page.waitForLoadState();
}

const session = async (context) =>
  (await context.cookies()).find((c) => c.name === "lab_session");

async function noTokens(page) {
  const body = await page.locator("body").innerText();
  expect(body).not.toContain("eyJ");
  for (const user of ["viewer", "stranger", "outsider"]) {
    expect(body).not.toContain(password(user));
  }
}

test("a mapped viewer sees only the synthetic view", async ({ page }) => {
  await signIn(page, "viewer");
  await expect(page.locator("body")).toContainText("Synthetic viewer");
  for (const [method, path] of [
    ["post", "/api/write"],
    ["get", "/api/journal"],
  ]) {
    expect((await page.request[method](path)).status()).toBe(403);
  }
  await noTokens(page);
});

test("users without the mapped group get no session", async ({ browser }) => {
  // stranger shares viewer's email address but not the group.
  for (const user of ["stranger", "outsider"]) {
    const context = await browser.newContext();
    const page = await context.newPage();
    await signIn(page, user);
    await expect(page.locator("body")).toHaveText(
      "Login failed: no mapped group.",
    );
    expect(await session(context)).toBeUndefined();
    await context.close();
  }
});

for (const [fault, reason] of [
  ["state", "state does not match this browser"],
  ["pkce", "code exchange refused"],
  ["nonce", "ID token"],
  ["audience", "ID token"],
  ["issuer", "ID token"],
  ["signature", "ID token"],
  ["expired", "ID token"],
]) {
  test(`a wrong ${fault} creates no session`, async ({ page, context }) => {
    await signIn(page, "viewer", fault);
    await expect(page.locator("body")).toContainText(`Login failed: ${reason}`);
    expect(await session(context)).toBeUndefined();
    await noTokens(page);
    // The same browser can still sign in correctly afterwards.
    await signIn(page, "viewer");
    await expect(page.locator("body")).toContainText("Synthetic viewer");
  });
}

test("logout and expiry end the local session", async ({ page, context }) => {
  const direct = { maxRedirects: 0 };
  await signIn(page, "viewer");
  const cookie = await session(context);
  expect(cookie).toBeDefined();
  await page.request.post("/logout", direct);
  const replay = await page.request.get("/", {
    ...direct,
    headers: { cookie: `lab_session=${cookie.value}` },
  });
  expect(replay.status()).toBe(303);
  expect(replay.headers().location).toBe("/login");

  await signIn(page, "viewer");
  expect((await page.request.get("/", direct)).status()).toBe(200);
  await page.waitForTimeout(46_000);
  expect((await page.request.get("/", direct)).status()).toBe(303);
});

test("a provider outage fails closed and recovers", async ({ browser }) => {
  const direct = { maxRedirects: 0 };
  const signedIn = await browser.newContext();
  const before = await signedIn.newPage();
  await signIn(before, "viewer");
  await expect(before.locator("body")).toContainText("Synthetic viewer");

  const midway = await browser.newContext();
  const login = await midway.newPage();
  await login.goto("/login");
  await login.fill("#username", "viewer");
  await login.fill("#password", password("viewer"));
  provider("stop");
  try {
    await login.click("#kc-login", { noWaitAfter: true });
    await login.waitForTimeout(2000);
    expect(await session(midway)).toBeUndefined();
    // A new login cannot reach the provider.
    const fresh = await (await browser.newContext()).newPage();
    await expect(fresh.goto("/login")).rejects.toThrow();
    // The local session issued before the outage stays valid until it expires.
    expect((await before.request.get("/", direct)).status()).toBe(200);
  } finally {
    provider("start");
  }
  const after = await (await browser.newContext()).newPage();
  await signIn(after, "viewer");
  await expect(after.locator("body")).toContainText("Synthetic viewer");
  await signedIn.close();
  await midway.close();
});
