// The installed service with a provider of identities, its sandbox and its outage.
const { test, expect } = require("@playwright/test");
const { step } = require("./guest");

test("people of a provider sign in, and Linux accounts once root lets them", async () => {
  test.setTimeout(300_000);
  const { exit, out, err } = step("test").cli.test;
  expect([exit, err]).toEqual([0, ""]);
  expect(out).toContain("Accounts   excluded");
  expect(out).toMatch(/^PKCE +S256$/m);
  expect(out).toMatch(/^Secret +accepted$/m);

  const people = step("people").cli;
  for (const [name, looks] of [
    ["ada", false],
    ["alice", true],
  ]) {
    const { status, back, page } = people[name];
    expect([status, back], name).toEqual(["200", "200"]);
    expect(page).toContain(`${name} (Home)`);
    expect(page).toContain(`https://id.example:8443#${name}`);
    expect(page.includes("account may only look"), name).toBe(looks);
  }
  for (const name of ["eve", "bare"]) {
    expect(people[name].back, name).toBe("403");
    expect(people[name].page).not.toContain("Signed in as");
  }

  // The file of the Linux account of the same name does not even appear.
  const settings = step("settings").cli;
  expect(settings.page).toContain('data-theme="nord"');
  expect(settings.files).toEqual([
    ["zino", "600", '[appearance]\ntheme = "nord"\n'],
  ]);
  expect([settings.directory, settings.home]).toEqual(["700", false]);
  expect(settings.renamed.page).toContain("bob (Home)");
  expect(settings.renamed.page).toContain('data-theme="nord"');

  const outage = step("outage").cli;
  expect(outage.start.status).toBe("503");
  expect(outage.start.page).toContain("linux_accounts = true");
  expect(outage.linux.status).toBe("403");
  expect(outage.linux.page).not.toContain("Signed in as");

  // Still without the provider.
  const accounts = step("accounts").cli;
  expect(accounts.start.status).toBe("503");
  expect(accounts.linux.status).toBe("200");
  expect(accounts.settings.page).toContain("<dd>alice</dd>");

  expect(step("recovered").cli.page).toContain("ada (Home)");
});
