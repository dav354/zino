// Sign-in to the service of Zino through a real provider. Zino is at localhost and the provider at
// 127.0.0.1, so for the browser they are different sites.
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const { test, expect } = require("@playwright/test");

const work = process.env.OIDC_WORK;
const kind = process.env.OIDC_KIND;
const issuer = fs.readFileSync(`${work}/issuer`, "utf8").trim();
const password = (user) =>
  fs.readFileSync(`${work}/${user}.password`, "utf8").trim();
const provider = (action) =>
  execFileSync("bash", [process.env.OIDC_PROVIDER, action, work], {
    stdio: "ignore",
  });
const log = () => fs.readFileSync(`${work}/service.log`, "utf8");

const form = {
  keycloak: ["#username", "#password", "#kc-login"],
  authelia: ["#username-textfield", "#password-textfield", "#sign-in-button"],
}[kind];

async function identify(page, user) {
  const [name, word, button] = form;
  await page.fill(name, user);
  await page.fill(word, password(user));
  await page.click(button);
}

/** From the page of Zino through the form of the provider, back to Zino. */
async function signIn(page, user, start) {
  if (start) await start();
  else {
    await page.goto("/login");
    await page.getByRole("link", { name: "Sign in with The lab" }).click();
  }
  await identify(page, user);
  await page.waitForURL((url) => url.hostname === "localhost");
}

const session = async (context) =>
  (await context.cookies()).find((c) => c.name.startsWith("zino_session_"));

const signedIn = (page) =>
  expect(page.getByRole("heading", { level: 1 })).toBeVisible();

test.afterEach(async ({ page }) => {
  fs.rmSync(`${work}/fault`, { force: true });
  const text = await page.content();
  expect(text).not.toContain("eyJ");
  for (const user of ["chief", "viewer", "stranger", "outsider"]) {
    expect(text).not.toContain(password(user));
  }
});

test("the test of the settings accepts the provider", () => {
  for (const what of ["Provider", "PKCE", "Keys", "Secret"]) {
    expect(log()).toMatch(new RegExp(`^test ${what}: Ok`, "m"));
  }
  expect(log()).toContain('test PKCE: Ok("S256")');
});

test("groups decide what an account may do", async ({ browser }) => {
  for (const [user, may] of [
    ["chief", true],
    ["viewer", false],
  ]) {
    const context = await browser.newContext({ ignoreHTTPSErrors: true });
    const page = await context.newPage();
    await signIn(page, user);
    await page.waitForURL("/");
    expect(await session(context)).toMatchObject({
      httpOnly: true,
      sameSite: "Strict",
    });
    await page.goto("/settings");
    await expect(page.locator("main")).toContainText(`${user} (The lab)`);
    await expect(page.locator("main")).toContainText(`${issuer}#`);
    const note = page.getByText("your account may only look");
    await expect(note).toHaveCount(may ? 0 : 1);
    // Without a plan nothing happens, but only a viewer is not even heard.
    const change = await page.request.post("/changes/snapshot", {
      form: { dataset: "tank/media" },
      headers: { origin: new URL(page.url()).origin },
    });
    expect(change.status() === 403).toBe(!may);
    await context.close();
  }
});

test("an account without a mapped group gets no session", async ({
  browser,
}) => {
  // stranger has the e-mail address of viewer, but not the group.
  for (const user of ["stranger", "outsider"]) {
    const context = await browser.newContext({ ignoreHTTPSErrors: true });
    const page = await context.newPage();
    await signIn(page, user);
    await expect(page.getByRole("alert")).toContainText(
      "has no access to Zino",
    );
    expect(await session(context)).toBeUndefined();
    await context.close();
  }
});

async function refused(page, context, reason) {
  await expect(page.getByRole("alert")).toBeVisible();
  expect(await session(context)).toBeUndefined();
  expect(log().trimEnd().split("\n").at(-1)).toMatch(reason);
}

for (const [fault, reason] of [
  ["audience", /audience/],
  ["issuer", /issuer/],
  ["expired", /expiry/],
  ["signature", /signature/],
]) {
  test(`a token with a wrong ${fault} opens no session`, async ({
    page,
    context,
  }) => {
    fs.writeFileSync(`${work}/fault`, fault);
    await signIn(page, "viewer");
    await refused(page, context, reason);
  });
}

test("the same key signs a token without a fault", async ({ page }) => {
  fs.writeFileSync(`${work}/fault`, "none");
  await signIn(page, "viewer");
  await page.waitForURL("/");
  await signedIn(page);
});

for (const [name, reason] of [
  ["state", /state/],
  ["nonce", /nonce/],
  ["code_challenge", /invalid_grant/],
]) {
  test(`an altered ${name} opens no session`, async ({ page, context }) => {
    await signIn(page, "viewer", async () => {
      const direct = { maxRedirects: 0 };
      const begun = await page.request.get(`/login/${kind}`, direct);
      const address = new URL(begun.headers().location);
      const value = address.searchParams.get(name);
      const first = value[0] === "A" ? "B" : "A";
      address.searchParams.set(name, first + value.slice(1));
      await page.goto(address.href);
    });
    await refused(page, context, reason);
  });
}

test("an answer counts once and signing out ends the session", async ({
  page,
  context,
}) => {
  let answer;
  page.on("request", (request) => {
    if (request.url().includes("/callback?")) answer = request.url();
  });
  await signIn(page, "viewer");
  await page.waitForURL("/");
  const { name, value } = await session(context);
  await page.request.post("/logout", { maxRedirects: 0 });
  const headers = { cookie: `${name}=${value}` };
  const old = await page.request.get("/settings", { headers, maxRedirects: 0 });
  expect(old.status()).not.toBe(200);
  await page.goto(answer);
  await refused(page, context, /state/);
});

test("without the provider nobody gets in another way", async ({ browser }) => {
  const options = { ignoreHTTPSErrors: true };
  const early = await (await browser.newContext(options)).newPage();
  await signIn(early, "viewer");
  await early.waitForURL("/");
  provider("stop");
  try {
    const context = await browser.newContext(options);
    const page = await context.newPage();
    // What Zino knows about the provider counts for a minute.
    await page.waitForTimeout(61_000);
    await page.goto(`/login/${kind}`);
    await expect(page.getByRole("alert")).toContainText("cannot be used now");
    await expect(page.locator("main")).toContainText("linux_accounts = true");
    await expect(page.locator("input[type=password]")).toHaveCount(0);
    const linux = { user: "ada", password: "correct" };
    const reply = await page.request.post("/login", { form: linux });
    expect(reply.status()).toBe(403);
    expect(await session(context)).toBeUndefined();
    // Whoever is in stays in, at most for eight hours.
    await early.reload();
    await signedIn(early);
  } finally {
    provider("start");
  }
  const later = await (await browser.newContext(options)).newPage();
  await later.waitForTimeout(6000);
  await signIn(later, "viewer");
  await later.waitForURL("/");
});
