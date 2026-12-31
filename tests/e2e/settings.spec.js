// Settings of people, written into their homes with their rights.
const { test, expect } = require("@playwright/test");
const { password, step } = require("./guest");
const { choose } = require("./settings");

const root = (page) => page.locator("html");
const theme = (page) => page.getByRole("combobox", { name: "Theme" });
const cannot = "cannot read or write ~/.config/zino/config.toml";

async function enter(browser, user) {
  const page = await browser.newPage();
  await page.goto("/login");
  await page.getByLabel("User name").fill(user);
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).toHaveURL(/\/$/);
  await page.goto("/settings");
  return page;
}

// Nothing is saved, and the page says why.
async function refused(page, text, why = cannot) {
  await page.goto("/settings");
  await theme(page).selectOption("dracula");
  await expect(page.getByRole("alert")).toContainText(why);
  expect(step("look").cli.host).toBe(text);
}

test("each person has a file that only this person can change", async ({
  browser,
}) => {
  test.setTimeout(300_000);
  const carol = await enter(browser, "carol");
  await choose(carol, "Theme", "dark");
  let seen = step("look").cli;
  expect(seen.carol).toEqual({
    text: '[appearance]\ntheme = "dark"\n',
    owner: "carol",
    group: "carol",
    mode: "600",
    above: "700",
    beside: ["config.toml"],
    link: false,
  });
  expect([seen.vera, seen.nohome, seen.host]).toEqual([null, null, null]);

  // The file of the host counts for everybody without an own choice, also before the sign-in.
  step("host");
  const nobody = await browser.newPage();
  await nobody.goto("/login");
  await expect(root(nobody)).toHaveAttribute("data-theme", "nord");
  await nobody.close();
  await carol.goto("/settings");
  await expect(root(carol)).toHaveAttribute("data-theme", "dark");
  await expect(root(carol)).toHaveAttribute("data-text-size", "large");
  const host = step("look").cli.host;

  // Someone who may only look still has a file.
  const vera = await enter(browser, "vera");
  await expect(root(vera)).toHaveAttribute("data-theme", "nord");
  await choose(vera, "Theme", "light");
  seen = step("look").cli;
  expect([seen.vera.owner, seen.vera.text]).toEqual([
    "vera",
    '[appearance]\ntheme = "light"\n',
  ]);
  expect(seen.carol.text).toContain("dark");

  // Without a home the settings of the host count.
  const nohome = await enter(browser, "nohome");
  await expect(root(nohome)).toHaveAttribute("data-theme", "nord");
  if (await theme(nohome).count()) await refused(nohome, host);
  const forged = await nohome.request.post("/settings/change", {
    form: { key: "theme", value: "dracula", seen: "" },
    headers: { origin: new URL(nohome.url()).origin },
  });
  expect(forged.status()).toBe(409);
  expect(step("look").cli.nohome).toBe(null);

  // Everything else in the file stays, and so do its rights.
  const edited = step("edit").cli.carol;
  await carol.goto("/settings");
  await expect(carol.getByRole("note")).toContainText("later");
  await choose(carol, "Theme", "nord");
  seen = step("look").cli.carol;
  expect(seen.text).toBe(edited.text.replace('"dark"', '"nord"'));
  expect([seen.mode, seen.beside]).toEqual(["640", ["config.toml"]]);

  // Root would follow these. Carol cannot write there, so Zino does not either.
  for (const way of ["link", "link-above", "foreign"]) {
    step(way);
    await refused(carol, host);
    step(`${way}-gone`);
  }
  expect(step("look").cli.carol.text).toBe(seen.text);

  // The helper dies before the new file takes the place of the old one.
  step("slow");
  await carol.goto("/settings");
  await theme(carol).selectOption("dracula");
  const after = step("kill").cli.carol;
  expect(after.text).toBe(seen.text);
  await expect(async () => {
    await carol.goto("/settings");
    await choose(carol, "Theme", "dracula");
  }).toPass({ timeout: 30_000 });
  seen = step("look").cli.carol;
  expect(seen.text).toContain('theme = "dracula"');
  expect(seen.beside).toEqual(["config.toml"]);
});
