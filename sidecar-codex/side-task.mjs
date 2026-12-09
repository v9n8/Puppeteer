// A side task (translation, probes) must leave no transcript behind. Either
// flag marks one: NO_TOOLS is the tool-less engine, NO_PERSIST the broker's
// generic "do not persist" switch (also set for Claude side tasks).
export function isSideTask(env) {
  return env.PUPPETEER_CODEX_NO_TOOLS === '1' || env.PUPPETEER_NO_PERSIST === '1'
}
