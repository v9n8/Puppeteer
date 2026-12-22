// Tests for the per-run git hooks (`git-hooks/` + puppeteer-git-hook.mjs) on real
// temp repos, wired the way the app wires a run: GIT_CONFIG_COUNT with
// `core.hooksPath=<git-hooks dir>` and no user / system git config. Every AI
// trace string lives in these fixtures only, never in a real commit.
// Run with: node --test sidecar-proxy/puppeteer-git-hook.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import os from 'node:os'
import path from 'node:path'
import fs from 'node:fs'
import { spawn, spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { checkPush, main, parsePushRefs } from './puppeteer-git-hook.mjs'

const HERE = path.dirname(fileURLToPath(import.meta.url))
const HOOKS = path.join(HERE, 'git-hooks')
const WIN = process.platform === 'win32'
const TRAILER = 'Co-Authored-By: Claude <noreply@anthropic.com>'

// githooks(5) of git 2.53 minus two: `push-to-checkout` (its presence alone
// replaces git's default updateInstead) and `fsmonitor-watchman` (git never looks
// it up in the hooks dir).
const HOOK_NAMES = [
  'applypatch-msg', 'pre-applypatch', 'post-applypatch', 'pre-commit', 'pre-merge-commit',
  'prepare-commit-msg', 'commit-msg', 'post-commit', 'pre-rebase', 'post-checkout', 'post-merge',
  'pre-push', 'pre-receive', 'update', 'proc-receive', 'post-receive', 'post-update',
  'reference-transaction', 'pre-auto-gc', 'post-rewrite', 'sendemail-validate', 'p4-changelist',
  'p4-prepare-changelist', 'p4-post-changelist', 'p4-pre-submit', 'post-index-change',
]

/** A temp root, by its real path: macOS's `/var` is a symlink, and a path
 * computed from the link (path.relative) would not lead where git goes. */
function tempRoot(t, label = 'puppeteer-hook-') {
  const root = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), label))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  return root
}

/** The env of a run's git: hooks on (`hooksDir`) or off (null). */
function gitEnv(root, hooksDir, extra = {}) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith('GIT_')))
  Object.assign(env, {
    HOME: root,
    GIT_CONFIG_GLOBAL: path.join(root, 'gitconfig'),
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_AUTHOR_NAME: 'An',
    GIT_AUTHOR_EMAIL: 'an@example.com',
    GIT_COMMITTER_NAME: 'An',
    GIT_COMMITTER_EMAIL: 'an@example.com',
  })
  if (hooksDir) {
    Object.assign(env, {
      GIT_CONFIG_COUNT: '1',
      GIT_CONFIG_KEY_0: 'core.hooksPath',
      GIT_CONFIG_VALUE_0: hooksDir.replaceAll('\\', '/'),
    })
  }
  return { ...env, ...extra }
}

function git(cwd, args, env, input) {
  const r = spawnSync('git', args, { cwd, env, input, encoding: 'utf8', timeout: 30_000, windowsHide: true })
  return { code: r.status, out: r.stdout ?? '', err: (r.stderr ?? '') + (r.error ? String(r.error) : '') }
}

function ok(cwd, args, env, input) {
  const r = git(cwd, args, env, input)
  assert.equal(r.code, 0, `git ${args.join(' ')}\n${r.err}`)
  return r.out
}

/** A new repo on `main` with one clean commit, made with hooks off. */
function repo(root, name = 'repo') {
  const dir = path.join(root, name)
  ok(root, ['init', '-q', '-b', 'main', dir], gitEnv(root, null))
  fs.writeFileSync(path.join(dir, 'a.txt'), 'a\n')
  ok(dir, ['add', 'a.txt'], gitEnv(root, null))
  ok(dir, ['commit', '-q', '-m', 'Start'], gitEnv(root, null))
  return dir
}

/** The raw message of HEAD, exactly as stored. */
function headMessage(dir, env) {
  const raw = ok(dir, ['cat-file', 'commit', 'HEAD'], env)
  return raw.slice(raw.indexOf('\n\n') + 2)
}

function writeHook(file, body) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.writeFileSync(file, `#!/bin/sh\n${body}\n`)
  fs.chmodSync(file, 0o755)
}

/** The hooks + the two modules they run, copied under a dir with a space. */
function hooksWithSpace(root) {
  const proxy = path.join(root, 'with space', 'sidecar-proxy')
  fs.mkdirSync(proxy, { recursive: true })
  fs.cpSync(HOOKS, path.join(proxy, 'git-hooks'), { recursive: true })
  for (const f of ['puppeteer-git-hook.mjs', 'ai-trace.mjs']) fs.copyFileSync(path.join(HERE, f), path.join(proxy, f))
  return path.join(proxy, 'git-hooks')
}

test('the wrappers: the decided list, LF, #!/bin/sh, executable, all the same', () => {
  const files = fs.readdirSync(HOOKS).sort()
  assert.deepEqual(files, [...HOOK_NAMES, 'puppeteer-chain.sh'].sort())
  const first = fs.readFileSync(path.join(HOOKS, HOOK_NAMES[0]))
  for (const f of files) {
    const bytes = fs.readFileSync(path.join(HOOKS, f))
    assert.ok(!bytes.includes(0x0d), `${f} has a CR`)
    if (f === 'puppeteer-chain.sh') continue
    assert.ok(bytes.toString('utf8').startsWith('#!/bin/sh\n'), f)
    assert.ok(bytes.equals(first), `${f} differs from ${HOOK_NAMES[0]}`)
    if (!WIN) assert.ok(fs.statSync(path.join(HOOKS, f)).mode & 0o111, `${f} is not executable`)
  }
})

for (const variant of ['plain path', 'path with a space']) {
  /** A root and the hooks dir for this variant. */
  const setup = (t) => {
    const base = tempRoot(t)
    if (variant === 'plain path') return { root: base, hooks: HOOKS }
    const root = path.join(base, 'a repo dir')
    fs.mkdirSync(root)
    return { root, hooks: hooksWithSpace(base) }
  }

  test(`${variant}: a trailing AI trailer is stripped from -m, -F and --no-verify commits`, (t) => {
    const { root, hooks } = setup(t)
    const dir = repo(root)
    const env = gitEnv(root, hooks)
    const r = git(dir, ['commit', '--allow-empty', '-m', 'Add export', '-m', 'Why it matters.', '-m', TRAILER], env)
    assert.equal(r.code, 0, r.err)
    assert.match(r.err, /removed AI trace line\(s\)/)
    assert.equal(headMessage(dir, env), 'Add export\n\nWhy it matters.\n')

    const file = path.join(root, 'msg.txt')
    fs.writeFileSync(file, `Add import\n\nBody.\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\n\n${TRAILER}\n`)
    ok(dir, ['commit', '--allow-empty', '-F', file], env)
    assert.equal(headMessage(dir, env), 'Add import\n\nBody.\n')

    // `--no-verify` skips commit-msg, not prepare-commit-msg.
    ok(dir, ['commit', '--allow-empty', '--no-verify', '-m', 'Add more', '-m', TRAILER], env)
    assert.equal(headMessage(dir, env), 'Add more\n')
  })

  test(`${variant}: a subject that is a trace fails the commit`, (t) => {
    const { root, hooks } = setup(t)
    const dir = repo(root)
    const env = gitEnv(root, hooks)
    const before = ok(dir, ['rev-parse', 'HEAD'], env)
    const r = git(dir, ['commit', '--allow-empty', '-m', 'Generated with Claude Code'], env)
    assert.notEqual(r.code, 0)
    assert.match(r.err, /subject line is an AI trace: "Generated with Claude Code"/)
    assert.match(r.err, /Write a subject that says what the change does/)
    assert.equal(ok(dir, ['rev-parse', 'HEAD'], env), before)
  })

  test(`${variant}: the repo's husky-style hook still runs on the cleaned message, its failure kept`, (t) => {
    const { root, hooks } = setup(t)
    const dir = repo(root)
    const env = gitEnv(root, hooks)
    ok(dir, ['config', 'core.hooksPath', '.husky/_'], env)
    writeHook(path.join(dir, '.husky', '_', 'commit-msg'), 'echo "$#" > marker\ncp "$1" seen-msg\nexit 0')
    ok(dir, ['commit', '--allow-empty', '-m', 'Add', '-m', TRAILER], env)
    assert.equal(fs.readFileSync(path.join(dir, 'marker'), 'utf8').trim(), '1')
    assert.equal(fs.readFileSync(path.join(dir, 'seen-msg'), 'utf8'), 'Add\n')

    writeHook(path.join(dir, '.husky', '_', 'commit-msg'), 'exit 3')
    const before = ok(dir, ['rev-parse', 'HEAD'], env)
    const r = git(dir, ['commit', '--allow-empty', '-m', 'Add again'], env)
    assert.notEqual(r.code, 0)
    assert.equal(ok(dir, ['rev-parse', 'HEAD'], env), before)
  })

  test(`${variant}: .git/hooks/pre-commit exiting 1 still blocks the commit`, (t) => {
    const { root, hooks } = setup(t)
    const dir = repo(root)
    const env = gitEnv(root, hooks)
    writeHook(path.join(dir, '.git', 'hooks', 'pre-commit'), 'echo blocked-by-repo >&2\nexit 1')
    const before = ok(dir, ['rev-parse', 'HEAD'], env)
    const r = git(dir, ['commit', '--allow-empty', '-m', 'Add'], env)
    assert.notEqual(r.code, 0)
    assert.match(r.err, /blocked-by-repo/)
    assert.equal(ok(dir, ['rev-parse', 'HEAD'], env), before)
  })

  test(`${variant}: a linked worktree runs the hook in the common .git/hooks`, (t) => {
    const { root, hooks } = setup(t)
    const dir = repo(root)
    const env = gitEnv(root, hooks)
    writeHook(path.join(dir, '.git', 'hooks', 'pre-commit'), 'pwd > ran-in')
    const wt = path.join(root, 'wt')
    ok(dir, ['worktree', 'add', '-q', '-b', 'side', wt], env)
    ok(wt, ['commit', '--allow-empty', '-m', 'In worktree', '-m', TRAILER], env)
    assert.ok(fs.existsSync(path.join(wt, 'ran-in')), 'the common pre-commit did not run')
    assert.equal(headMessage(wt, env), 'In worktree\n')
  })

  test(`${variant}: push refuses unpublished traced commits only, the repo pre-push gets the same stdin and args`, (t) => {
    const { root, hooks } = setup(t)
    const dir = repo(root)
    const env = gitEnv(root, hooks)
    const off = gitEnv(root, null)
    const bare = path.join(root, 'remote.git')
    ok(root, ['init', '-q', '--bare', bare], off)
    ok(dir, ['remote', 'add', 'origin', bare], off)
    writeHook(
      path.join(dir, '.git', 'hooks', 'pre-push'),
      'printf "%s %s\\n" "$1" "$2" >> "$PUSH_LOG.args"\ncat >> "$PUSH_LOG.stdin"\necho --- >> "$PUSH_LOG.stdin"',
    )
    const log = path.join(root, 'push')
    const pushEnv = { ...env, PUSH_LOG: log }
    const offEnv = { ...off, PUSH_LOG: log }
    const zero = '0'.repeat(40)
    const head = () => ok(dir, ['rev-parse', 'HEAD'], env).trim()

    ok(dir, ['push', '-q', 'origin', 'main'], pushEnv)
    const c1 = head()
    assert.equal(fs.readFileSync(`${log}.args`, 'utf8'), `origin ${bare}\n`)
    assert.equal(fs.readFileSync(`${log}.stdin`, 'utf8'), `refs/heads/main ${c1} refs/heads/main ${zero}\n---\n`)

    // A traced commit made with the hooks off (no run env).
    ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add traced', '-m', TRAILER], off)
    const t1 = head()
    const r = git(dir, ['push', '-q', 'origin', 'main'], pushEnv)
    assert.notEqual(r.code, 0)
    assert.match(r.err, /push refused — 1 commit\(s\) not on any remote yet carry AI traces/)
    assert.ok(r.err.includes(`${t1.slice(0, 10)} Add traced`), r.err)
    assert.ok(r.err.includes(TRAILER), r.err)
    assert.equal(fs.readFileSync(`${log}.args`, 'utf8').split('\n').length, 2, 'the repo hook ran after a refusal')

    // Published with the hooks off: a later push does not rescan it.
    ok(dir, ['push', '-q', 'origin', 'main'], offEnv)
    ok(dir, ['fetch', '-q', 'origin'], off)
    ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add clean'], env)
    const c2 = head()
    ok(dir, ['push', '-q', 'origin', 'main'], pushEnv)
    const stdin = fs.readFileSync(`${log}.stdin`, 'utf8').split('---\n')
    assert.equal(stdin.at(-2), `refs/heads/main ${c2} refs/heads/main ${t1}\n`)
  })

  test(`${variant}: with no repo hooks every wrapper exits 0`, (t) => {
    const { root, hooks } = setup(t)
    const dir = repo(root)
    const env = gitEnv(root, hooks)
    const msg = path.join(root, 'clean-msg')
    fs.writeFileSync(msg, 'Add\n')
    for (const name of HOOK_NAMES) {
      const args = name === 'prepare-commit-msg' || name === 'commit-msg' ? [msg] : []
      const r = git(dir, ['hook', 'run', name, '--', ...args], env)
      assert.equal(r.code, 0, `${name}: ${r.err}`)
    }
  })
}

test("PUPPETEER_GIT_HOOKS_OWN_ONLY keeps the AI-trace check and skips the repo's hooks", (t) => {
  const root = tempRoot(t)
  const dir = repo(root)
  const off = gitEnv(root, null)
  const own = gitEnv(root, HOOKS, { PUPPETEER_GIT_HOOKS_OWN_ONLY: '1' })
  const bare = path.join(root, 'remote.git')
  ok(root, ['init', '-q', '--bare', bare], off)
  ok(dir, ['remote', 'add', 'origin', bare], off)
  ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add traced', '-m', TRAILER], off)
  const marker = path.join(root, 'repo-hook-ran')
  for (const name of ['pre-push', 'reference-transaction']) {
    writeHook(path.join(dir, '.git', 'hooks', name), `echo ${name} >> '${marker.replaceAll('\\', '/')}'`)
  }
  const r = git(dir, ['push', '-q', 'origin', 'main'], own)
  assert.notEqual(r.code, 0)
  assert.match(r.err, /push refused — 1 commit\(s\) not on any remote yet carry AI traces/)
  ok(dir, ['reset', '-q', '--hard', 'HEAD~1'], own)
  ok(dir, ['push', '-q', 'origin', 'main'], own)
  assert.ok(!fs.existsSync(marker), fs.existsSync(marker) ? fs.readFileSync(marker, 'utf8') : '')
  // Control: the same hooks without the flag chain to the repo's.
  ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add clean'], gitEnv(root, HOOKS))
  assert.ok(fs.existsSync(marker), 'the repo hook did not run without the flag')
})

/**
 * git with a deadline: a hook that re-runs itself forever is killed with its
 * whole process group (it re-execs, so killing git alone would leave it looping).
 */
function gitBounded(cwd, args, env, ms) {
  const child = spawn('git', args, { cwd, env, detached: !WIN, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true })
  let err = ''
  child.stderr.on('data', (d) => { err += d })
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      try {
        if (WIN) child.kill()
        else process.kill(-child.pid, 'SIGKILL')
      } catch {
        // Already gone.
      }
      resolve({ code: null, err, timedOut: true })
    }, ms)
    child.on('close', (code) => {
      clearTimeout(timer)
      resolve({ code, err, timedOut: false })
    })
  })
}

test("a relative core.hooksPath pointing back at the run's hooks dir does not loop", async (t) => {
  const root = tempRoot(t)
  const dir = repo(root)
  const env = gitEnv(root, HOOKS)
  const rel = path.relative(dir, HOOKS).replaceAll('\\', '/')
  ok(dir, ['config', 'core.hooksPath', rel], env)
  // The repo's hook dir really is the run's (else this checks nothing).
  assert.equal(fs.realpathSync(path.resolve(dir, rel)), fs.realpathSync(HOOKS))
  const r = await gitBounded(dir, ['commit', '--allow-empty', '-m', 'Add', '-m', TRAILER], env, 10_000)
  assert.equal(r.timedOut, false, 'the hook re-ran itself without end')
  assert.equal(r.code, 0, r.err)
  assert.equal(headMessage(dir, env), 'Add\n')
})

test('a repo hook without the exec bit is skipped, as git does', { skip: WIN && 'no exec bit on Windows' }, (t) => {
  const root = tempRoot(t)
  const dir = repo(root)
  const env = gitEnv(root, HOOKS)
  writeHook(path.join(dir, '.git', 'hooks', 'pre-commit'), 'exit 1')
  fs.chmodSync(path.join(dir, '.git', 'hooks', 'pre-commit'), 0o644)
  ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add'], env)
})

test('an unreadable commit message file fails the commit hook (fail-closed)', () => {
  const said = []
  const code = main(['commit-msg', path.join(os.tmpdir(), 'puppeteer-no-such-dir', 'COMMIT_EDITMSG')], {
    stderr: { write: (s) => said.push(s) },
  })
  assert.equal(code, 1)
  assert.match(said.join(''), /cannot read the commit message to check it for AI traces \(ENOENT\)/)
})

test("checkPush: the remote's old tip is excluded too, and dropped when this clone lacks it", () => {
  const calls = []
  const ref = 'refs/heads/x 1111111111111111111111111111111111111111 refs/heads/x 2222222222222222222222222222222222222222\n'
  const git = (args) => {
    calls.push(args)
    if (calls.length === 1) throw new Error('fatal: bad object 2222')
    return ''
  }
  assert.equal(checkPush(ref, git, { write: () => {} }), 0)
  const base = ['log', '-z', '--format=%H%x00%B', '1111111111111111111111111111111111111111', '--not', '--remotes']
  assert.deepEqual(calls, [[...base, '2222222222222222222222222222222222222222'], base])
})

test('frequent hooks and messages without an AI word never start node', { skip: WIN && 'a sh fake node' }, (t) => {
  const root = tempRoot(t)
  const dir = repo(root)
  const bin = path.join(root, 'bin')
  const calls = path.join(root, 'node-calls')
  writeHook(path.join(bin, 'node'), `echo "$2" >> "${calls}"\nexit 7`)
  const env = gitEnv(root, HOOKS, { PATH: `${bin}${path.delimiter}${process.env.PATH}` })
  fs.writeFileSync(path.join(dir, 'b.txt'), 'b\n')
  ok(dir, ['add', 'b.txt'], env) // post-index-change
  ok(dir, ['status', '--short'], env)
  ok(dir, ['update-ref', 'refs/heads/x', 'HEAD'], env) // reference-transaction
  ok(dir, ['checkout', '-q', 'x'], env) // post-checkout
  ok(dir, ['commit', '-q', '-m', 'Add b', '-m', 'Plain body.'], env) // fast path: no AI word
  // Letters a Unicode-folding grep would match through `ſ` (s) or a stray `K` (k).
  ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Make the parser skip blanks', '-m', 'Keep it quick, SKIP LOCKS.'], env)
  ok(dir, ['cherry-pick', '--allow-empty', '--keep-redundant-commits', 'HEAD'], env)
  assert.ok(!fs.existsSync(calls), 'node started without a reason')
  const r = git(dir, ['commit', '-q', '--allow-empty', '-m', 'Fix the Claude sidecar'], env)
  assert.equal(r.code, 1) // the fake node's refusal
  assert.equal(fs.readFileSync(calls, 'utf8'), 'prepare-commit-msg\n')
})

test('without node on PATH git still works and a commit fails closed', { skip: WIN && 'PATH without node' }, (t) => {
  if (['/usr/bin/node', '/bin/node'].some((p) => fs.existsSync(p))) return t.skip('node in /usr/bin or /bin')
  const root = tempRoot(t)
  const dir = repo(root)
  const bin = path.join(root, 'bin')
  fs.mkdirSync(bin)
  const realGit = spawnSync('sh', ['-c', 'command -v git'], { encoding: 'utf8' }).stdout.trim()
  fs.symlinkSync(realGit, path.join(bin, 'git'))
  const env = gitEnv(root, HOOKS, { PATH: `${bin}:/usr/bin:/bin` })
  ok(dir, ['update-ref', 'refs/heads/y', 'HEAD'], env)
  ok(dir, ['status', '--short'], env)
  ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add'], env) // no AI word: node not needed
  const r = git(dir, ['commit', '--allow-empty', '-m', 'Add', '-m', TRAILER], env)
  assert.notEqual(r.code, 0)
  assert.match(r.err, /node not found on PATH, so the AI-trace check for prepare-commit-msg cannot run/)
})

test('checkPush: deletions are skipped, a git failure refuses the push', () => {
  const said = []
  const stderr = { write: (s) => said.push(s) }
  const zero = '0'.repeat(40)
  assert.deepEqual(parsePushRefs(`(delete) ${zero} refs/heads/x abc\n\nbad line\n`), [
    { localRef: '(delete)', localSha: zero, remoteRef: 'refs/heads/x', remoteSha: 'abc' },
  ])
  assert.equal(checkPush(`(delete) ${zero} refs/heads/x abc\n`, () => assert.fail('no git for a deletion'), stderr), 0)
  const boom = () => {
    throw new Error('fatal: bad object')
  }
  assert.equal(checkPush(`refs/heads/x abc refs/heads/x ${zero}\n`, boom, stderr), 1)
  assert.match(said.join(''), /push refused — cannot list the commits to check them for AI traces \(fatal: bad object\)/)
})

test('hook stderr stays within 5 lines however many traces there are', (t) => {
  const root = tempRoot(t)
  const dir = repo(root)
  const env = gitEnv(root, HOOKS)
  const trailers = Array.from({ length: 9 }, (_, i) => `Co-Authored-By: Claude ${i} <noreply@anthropic.com>`)
  const r = git(dir, ['commit', '-q', '--allow-empty', '-m', 'Add', '-m', trailers.join('\n')], env)
  assert.equal(r.code, 0, r.err)
  const lines = r.err.trimEnd().split('\n')
  assert.ok(lines.length <= 5, r.err)
  assert.match(lines.at(-1), /… and 6 more/)
  assert.equal(headMessage(dir, env), 'Add\n')

  const said = []
  const log = Array.from({ length: 8 }, (_, i) => `${String(i).repeat(40)}\0Traced ${i}\n\n${trailers[0]}\n${trailers[1]}\n\0`).join('')
  const ref = `refs/heads/x ${'a'.repeat(40)} refs/heads/x ${'0'.repeat(40)}\n`
  assert.equal(checkPush(ref, () => log, { write: (s) => said.push(s) }), 1)
  const out = said.join('').trimEnd().split('\n')
  assert.equal(out.length, 5, said.join(''))
  assert.match(out[0], /push refused — 8 commit\(s\) not on any remote yet carry AI traces\. Remove those lines/)
  assert.equal(out[1], `  ${'0'.repeat(10)} Traced 0: ${trailers[0]} (+1 more)`)
  assert.equal(out[4], '  … and 5 more')
})

test('GIT_CONFIG_* the app was started with still pick the repo hooks dir', (t) => {
  const root = tempRoot(t)
  const dir = repo(root)
  const own = path.join(root, 'own-hooks')
  writeHook(path.join(own, 'pre-commit'), 'echo ran > "$OWN_MARK"')
  // Entry 0 is the user's own (kept by the app), entry 1 the run's.
  const env = gitEnv(root, null, {
    GIT_CONFIG_COUNT: '2',
    GIT_CONFIG_KEY_0: 'core.hooksPath',
    GIT_CONFIG_VALUE_0: own.replaceAll('\\', '/'),
    GIT_CONFIG_KEY_1: 'core.hooksPath',
    GIT_CONFIG_VALUE_1: HOOKS.replaceAll('\\', '/'),
    PUPPETEER_GIT_CONFIG_BASE: '1',
    OWN_MARK: path.join(root, 'own-mark'),
  })
  ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add', '-m', TRAILER], env)
  assert.ok(fs.existsSync(path.join(root, 'own-mark')), "the user's own hooks dir was not used")
  assert.equal(headMessage(dir, env), 'Add\n')
})

test('a trace spelled with a case-folding letter still reaches the check', (t) => {
  const root = tempRoot(t)
  const dir = repo(root)
  const env = gitEnv(root, HOOKS)
  for (const name of ['Windſurf', 'Curſor']) {
    ok(dir, ['commit', '-q', '--allow-empty', '-m', 'Add', '-m', `Co-Authored-By: ${name} <w@x.y>`], env)
    assert.equal(headMessage(dir, env), 'Add\n', name)
  }
})
