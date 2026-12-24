// Sign in to the invented NAS once; every test starts with this session.
const { request } = require("@playwright/test");

module.exports = async (config) => {
  const { baseURL, storageState } = config.projects[0].use;
  const context = await request.newContext({ baseURL });
  const reply = await context.post("/login", {
    form: { user: "alice", password: "correct" },
    maxRedirects: 0,
  });
  if (reply.status() !== 303) throw new Error(`login: ${reply.status()}`);
  await context.storageState({ path: storageState });
  await context.dispose();
};
