// Paths that are refused, and a filesystem that moves with its child.
const { test, expect } = require("@playwright/test");
const { signIn, step } = require("./guest");

const move = "tank/media/move";

test("a mountpoint is chosen, changed and refused", async ({ browser }) => {
  test.setTimeout(180_000);
  const page = await browser.newPage({ javaScriptEnabled: false });
  await signIn(page);
  const problem = page.locator("[data-reason]");
  const apply = page.getByRole("button", { name: "Apply" });

  const preview = async (path) => {
    await page.goto(`/changes/mountpoint?dataset=${move}`);
    await page.locator('[name="mountpoint"]').fill(path);
    await page.getByRole("button", { name: "Preview change" }).click();
  };
  const at = ({ datasets }, name) => {
    const { mounted, mountpoint } = datasets.datasets[name].properties;
    return [mounted.value, mountpoint.value];
  };
  const mountedAt = (path) => {
    const reading = step("where");
    expect(at(reading, move)).toEqual(["yes", path]);
    expect(at(reading, `${move}/child`)).toEqual(["yes", `${path}/child`]);
    expect(reading.cli).toEqual([`${path}/child/note`]);
  };

  for (const [path, text] of [
    ["/etc/zino", "belongs to the system"],
    ["/mnt/../etc", "without a / at its end"],
    ["/mnt/media/photos", "is the mountpoint of tank/media/photos"],
    ["/mnt/media/move/child/in", "inside the filesystem"],
  ]) {
    await preview(path);
    await expect(problem).toContainText(text);
    await expect(apply).toHaveCount(0);
  }
  for (const [path, reason] of [
    ["/mnt/full", "mountpoint_in_use"],
    ["/mnt/mount", "mountpoint_in_use"],
    ["/mnt/link", "unsafe_mountpoint"],
    ["/mnt/link/new", "unsafe_mountpoint"],
    ["/mnt/open/new", "unsafe_mountpoint"],
    ["/mnt/owned/new", "unsafe_mountpoint"],
  ]) {
    await preview(path);
    await apply.click();
    await expect(problem, path).toHaveAttribute("data-reason", reason);
  }

  step("share");
  await preview("/mnt/new/deep");
  await expect(problem).toContainText(`Zino shares ${move}/child.`);
  step("unshare");

  step("busy");
  await preview("/mnt/new/deep");
  await apply.click();
  await expect(problem).toHaveAttribute("data-reason", "in_use");
  await expect(page.locator("main [data-native]")).toContainText(
    /^cannot unmount /,
  );
  mountedAt("/mnt/media/move");
  step("unbusy");

  const done = async (path) => {
    await preview(path);
    await apply.click();
    await expect(page.locator("h1")).toContainText("Done: move");
  };
  await done("/mnt/new/deep");
  mountedAt("/mnt/new/deep");
  await done("/mnt/empty");
  mountedAt("/mnt/empty");
  await done("");
  mountedAt("/mnt/media/move");

  const create = async (path) => {
    await page.goto("/changes/create?dataset=tank/media");
    await page.locator('[name="name"]').fill("films");
    await page.locator("summary", { hasText: "Advanced" }).click();
    await page.locator('[name="mountpoint"]').fill(path);
    await page.getByRole("button", { name: "Preview creation" }).click();
    await apply.click();
  };
  await create("/mnt/open/films");
  await expect(problem).toHaveAttribute("data-reason", "unsafe_mountpoint");
  await create("/mnt/films");
  await expect(page.locator("h1")).toContainText("Done: create");
  expect(at(step("where"), "tank/media/films")).toEqual(["yes", "/mnt/films"]);
  await page.close();
});
