// Runs as Tauri's beforeBundleCommand. The Claude sidecar is bundled as a plain
// resource directory, so a build from a fresh clone without
// `npm --prefix sidecar install` silently ships an app whose chat fails with
// "Cannot find package '@anthropic-ai/claude-agent-sdk'". Install the deps when
// missing and fail the bundle if the SDK or its native CLI is still absent.
//
// The CLI checked is the one of the bundle's target architecture (TAURI_ENV_ARCH),
// not the build machine's: the release bundles the x64 macOS app on an arm64
// runner, and `npm ci` there would install the arm64 CLI into the x64 app.
import { execFileSync } from 'node:child_process'
import { existsSync, realpathSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const NPM_CPU = { aarch64: 'arm64', x86_64: 'x64' }

/** The npm cpu of the bundle target: Tauri's arch name mapped, or the host's when Tauri set none. */
export function targetCpu(tauriArch, hostArch) {
  if (!tauriArch) return hostArch
  const cpu = NPM_CPU[tauriArch]
  if (!cpu) throw new Error(`unsupported target arch '${tauriArch}'; bundle one architecture at a time`)
  return cpu
}

/** The SDK's native CLI under `@anthropic-ai/`; the SDK looks for `claude.exe` on Windows. */
export function nativeCliPath(platform, cpu) {
  return `claude-agent-sdk-${platform}-${cpu}/${platform === 'win32' ? 'claude.exe' : 'claude'}`
}

function main() {
  const sidecarDir = join(dirname(fileURLToPath(import.meta.url)), '..', 'sidecar')
  const scope = join(sidecarDir, 'node_modules', '@anthropic-ai')
  const sdk = join(scope, 'claude-agent-sdk', 'package.json')
  let cpu
  try {
    cpu = targetCpu(process.env.TAURI_ENV_ARCH, process.arch)
  } catch (e) {
    console.error(`[ensure-sidecar-deps] ${e instanceof Error ? e.message : e}`)
    process.exit(1)
  }
  // Tauri does not cross-compile between OSes, so the platform is always the host's.
  const nativeCli = join(scope, nativeCliPath(process.platform, cpu))
  const ready = () => existsSync(sdk) && existsSync(nativeCli)

  if (!ready()) {
    if (cpu !== process.arch) {
      console.error(
        `[ensure-sidecar-deps] missing ${existsSync(sdk) ? nativeCli : sdk} for target ${cpu} (host ${process.arch}); ` +
          `install it with \`npm ci --omit=dev --cpu=${cpu} --ignore-scripts\` in sidecar/`,
      )
      process.exit(1)
    }
    console.log('[ensure-sidecar-deps] sidecar dependencies missing, running npm ci --omit=dev --ignore-scripts')
    execFileSync('npm', ['ci', '--omit=dev', '--ignore-scripts'], { cwd: sidecarDir, stdio: 'inherit' })
  }

  if (!ready()) {
    console.error(
      `[ensure-sidecar-deps] still missing ${existsSync(sdk) ? nativeCli : sdk}; ` +
        'run `npm --prefix sidecar install` and rebuild',
    )
    process.exit(1)
  }
  console.log(`[ensure-sidecar-deps] sidecar dependencies OK (${process.platform}-${cpu})`)
}

// realpath on both sides: import.meta.url is already resolved, argv[1] may not be.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) main()
