// What a codex app-server can do, by the version Rust read from `codex --version`
// (PUPPETEER_CODEX_VERSION): per method, true (has it), false (has not) or null
// (not known: tried, and the next one tried when the app-server refuses it).
//
// Sources (fixtures/*.methods.json, written by fixtures/extract-methods.mjs):
// - codex-cli 0.133.0-alpha.1, the oldest Puppeteer supports: its
//   `app-server generate-json-schema` has thread/rollback and no thread/revert.
// - openai/codex@d15bf1d (main, 2026-11): thread/rollback is removed
//   (codex-rs/app-server/README.md "Thread rollback") and
//   thread/revert { threadId, beforeTurnId } replaces it
//   (codex-rs/app-server-protocol/src/protocol/common.rs).
// Which release first has thread/revert, and which first drops thread/rollback,
// is not known (no release tag was checked), so both are null after 0.133.
// 0.0.x is a build from source, of any age: not known either.
// externalAgentConfig/import (AC-19 experiment: a Claude session imported as a
// thread) is in both lists; it is only marked as there for 0.133, the one
// version whose session import was read (codex-rs/app-server/src/
// request_processors/external_agent_config_processor.rs at rust-v0.133.0-alpha.1).
// - codex-cli 0.154.0 (`app-server generate-json-schema --experimental`):
//   thread/compact/start { threadId } and review/start { threadId, target } (the
//   `/compact` and `/review` of slash.mjs). Both are in all three lists, so they
//   are marked as there for the releases read, 0.133 to 0.154, and tried on any other.
//   skills/list and plugin/list (the `/` list, slash-catalog.mjs) are in all three
//   lists too, and marked the same way.
//   thread/backgroundTerminals/list and /terminate (bg-terminals.mjs) are in the
//   0.154 list and not in 0.133's (which has /clean only): marked as there from
//   0.154, missing for 0.133, and not known for the releases between.
export function codexCaps(version) {
  const m = /^(\d+)\.(\d+)\./.exec(version || '')
  const upTo133 = !!m && Number(m[1]) === 0 && Number(m[2]) >= 1 && Number(m[2]) <= 133
  const is133 = !!m && Number(m[1]) === 0 && Number(m[2]) === 133
  const from154 = !!m && Number(m[1]) === 0 && Number(m[2]) >= 154
  const bgTerminals = from154 ? true : is133 ? false : null
  const slash = !!m && Number(m[1]) === 0 && Number(m[2]) >= 133 && Number(m[2]) <= 154 ? true : null
  return {
    'thread/rollback': upTo133 ? true : null,
    'thread/revert': upTo133 ? false : null,
    'externalAgentConfig/import': is133 ? true : null,
    'thread/compact/start': slash,
    'review/start': slash,
    'skills/list': slash,
    'plugin/list': slash,
    'thread/backgroundTerminals/list': bgTerminals,
    'thread/backgroundTerminals/terminate': bgTerminals,
  }
}

// The app-server does not know the method: a plain -32601, or -32600 with
// "unknown variant `<method>`" (how openai/codex@d15bf1d refuses a removed one,
// codex-rs/app-server/src/message_processor.rs `deserialize_client_request`).
export function unknownMethod(response, method) {
  const e = response?.error
  return !!e && (e.code === -32601 || (e.message || '').includes(`unknown variant \`${method}\``))
}

// The calls that drop a thread's last turns (Rewind, Fork), in the order to try
// them. thread/revert only takes a thread in codex's paginated history format
// (`historyMode: "paginated"` on the thread, which a codex without that format
// does not report), so such a thread tries it first and any other thread tries
// thread/rollback first.
export function rewindMethods(caps, historyMode) {
  const order = historyMode === 'paginated'
    ? ['thread/revert', 'thread/rollback']
    : ['thread/rollback', 'thread/revert']
  return order.filter((method) => caps[method] !== false)
}
