// A fake Puppeteer git proxy for tests: Basic auth `puppeteer:<token>` (or an
// account name as the user), then `git http-backend` serving the bare repos
// under `root` on /git/example.test/…; any other path answers 404, as the real
// proxy does. `proxy.denyPush = true` answers receive-pack with 403, the way a
// declined push fails. `seen`: `<METHOD> <path> auth=<user|no>` per request.

import { execFileSync, spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gitBinary } from './github-broker-git.mjs'

const HOST = '/git/example.test'

export async function startGitProxy({ root, token, denyPush = false }) {
  const seen = []
  const proxy = { seen, denyPush }
  const server = createServer((req, res) => {
    const url = new URL(req.url, 'http://x')
    const [scheme, encoded] = (req.headers.authorization ?? '').split(' ')
    const [user, password] = scheme === 'Basic' ? Buffer.from(encoded ?? '', 'base64').toString().split(/:(.*)/s, 2) : []
    seen.push(`${req.method} ${url.pathname} auth=${user ?? 'no'}`)
    if (password !== token) {
      res.writeHead(401, { 'WWW-Authenticate': 'Basic realm="puppeteer"' })
      return res.end()
    }
    if (!url.pathname.startsWith(`${HOST}/`)) {
      res.writeHead(404)
      return res.end('not a git endpoint')
    }
    if (proxy.denyPush && (url.pathname.endsWith('/git-receive-pack') || url.searchParams.get('service') === 'git-receive-pack')) {
      res.writeHead(403)
      return res.end('push declined')
    }
    const cgi = spawn(gitBinary(process.platform), ['http-backend'], {
      windowsHide: true,
      env: {
        ...plainEnv(root),
        GIT_PROJECT_ROOT: root, GIT_HTTP_EXPORT_ALL: '1', REMOTE_USER: user,
        PATH_INFO: url.pathname.slice(HOST.length), QUERY_STRING: url.search.slice(1), REQUEST_METHOD: req.method,
        CONTENT_TYPE: req.headers['content-type'] ?? '', HTTP_CONTENT_ENCODING: req.headers['content-encoding'] ?? '',
        ...(req.headers['content-length'] ? { CONTENT_LENGTH: req.headers['content-length'] } : {}),
      },
    })
    req.pipe(cgi.stdin)
    let head = Buffer.alloc(0)
    let sent = false
    cgi.stdout.on('data', (chunk) => {
      if (sent) return res.write(chunk)
      head = Buffer.concat([head, chunk])
      const end = head.indexOf('\r\n\r\n')
      if (end < 0) return
      sent = true
      const headers = head.subarray(0, end).toString().split('\r\n').map((l) => l.split(/:\s*(.*)/s, 2))
      const status = Number((headers.find(([k]) => /^status$/i.test(k))?.[1] ?? '200').split(' ')[0])
      res.writeHead(status, Object.fromEntries(headers.filter(([k]) => !/^status$/i.test(k))))
      res.write(head.subarray(end + 4))
    })
    cgi.on('close', () => {
      if (!sent) res.writeHead(500)
      res.end()
    })
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  proxy.base = `http://127.0.0.1:${server.address().port}`
  proxy.close = () => new Promise((resolve) => {
    server.close(() => resolve())
    server.closeAllConnections() // git keeps its connection alive
  })
  return proxy
}

const slash = (p) => p.replace(/\\/g, '/')

// The run's git env as wire_git_config and the proxy wiring build it
// (src-tauri/src/commands/runs/start_wiring.rs, runs/broker/proxy/wiring.rs),
// with the real credential helper, for the account host example.test.
export function runGitEnv(base, token) {
  const helper = slash(fileURLToPath(new URL('../sidecar-proxy/git-credential-puppeteer', import.meta.url)))
  const entries = [
    ['credential.helper', ''],
    ['credential.helper', `!"${slash(process.execPath)}" "${helper}"`],
    ['credential.useHttpPath', 'false'],
    [`http.${base}/.proxy`, ''],
    [`url.${base}/git/example.test/.insteadOf`, 'https://example.test/'],
  ]
  const env = { GIT_CONFIG_COUNT: String(entries.length), PUPPETEER_PROXY_URL: base, PUPPETEER_PROXY_TOKEN: token, GIT_TERMINAL_PROMPT: '0', NO_PROXY: '127.0.0.1', no_proxy: '127.0.0.1' }
  entries.forEach(([key, value], i) => {
    env[`GIT_CONFIG_KEY_${i}`] = key
    env[`GIT_CONFIG_VALUE_${i}`] = value
  })
  return env
}

// The test's own env for git run outside the tool: no inherited GIT_* (a run's
// hooksPath or proxy entries) and `home` as HOME, so no global config applies.
export function plainEnv(home) {
  return { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^GIT_/i.test(k))), HOME: home }
}

// git outside the tool, as the test's user.
export function localGit(cwd, home, ...args) {
  return execFileSync(gitBinary(process.platform), ['-c', 'user.name=t', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', ...args],
    { cwd, env: plainEnv(home), stdio: 'pipe', windowsHide: true }).toString().trim()
}

// `<root>/o/r.git` (bare, with refs/pull/7/head) and the work repo `work`,
// whose origin is https://example.test/o/r.git. Returns the PR head sha.
export function seedRepos(root, work, home) {
  const git = (cwd, ...args) => localGit(cwd, home, ...args)
  mkdirSync(root, { recursive: true })
  const bare = join(root, 'o', 'r.git')
  const up = join(root, 'up')
  git(root, 'init', '-q', '--bare', bare)
  git(root, 'init', '-q', up)
  git(up, 'commit', '-q', '--allow-empty', '-m', 'pr head')
  git(up, 'push', '-q', bare, 'HEAD:refs/pull/7/head')
  git(root, 'init', '-q', work)
  git(work, 'remote', 'add', 'origin', 'https://example.test/o/r.git')
  return git(up, 'rev-parse', 'HEAD')
}
