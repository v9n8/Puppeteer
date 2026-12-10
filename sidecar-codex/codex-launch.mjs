// How to start codex. On Windows npm installs `codex.cmd`, which node refuses
// to spawn without a shell (EINVAL); the host then resolves the shim to its JS
// entry (PUPPETEER_CODEX_ENTRY, `runs/codex_shim.rs`), run here with this same
// node. A bin that is itself a script (the tests' .mjs fixtures) is run with
// node too, on every OS: Windows cannot start a script without a shell.
// Otherwise the binary itself (native codex.exe, macOS / Linux). `--` keeps a
// path that starts with `-` from being read as a node option.
const SCRIPT = /\.(?:mjs|cjs|js)$/i

export function codexLaunch(bin, args, entry = process.env.PUPPETEER_CODEX_ENTRY) {
  if (entry) return { command: process.execPath, args: ['--', entry, ...args] }
  if (bin && SCRIPT.test(bin)) return { command: process.execPath, args: ['--', bin, ...args] }
  return { command: bin || 'codex', args }
}
