// How to start codex. On Windows npm installs `codex.cmd`, which node refuses
// to spawn without a shell (EINVAL); the host then resolves the shim to its JS
// entry (PUPPETEER_CODEX_ENTRY, `runs/codex_shim.rs`), run here with this same
// node. Without an entry, the binary itself (native codex.exe, macOS / Linux).
export function codexLaunch(bin, args, entry = process.env.PUPPETEER_CODEX_ENTRY) {
  return entry ? { command: process.execPath, args: [entry, ...args] } : { command: bin || 'codex', args }
}
