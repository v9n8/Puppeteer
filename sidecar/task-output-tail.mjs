// Live output of a running Bash command, view-only.
//
// The SDK hands a Bash command's output back only with its final tool result,
// so a long command shows an empty card until it ends. While it runs, the
// Claude CLI writes the output (stdout + stderr, raw bytes) to its own file
// `<root>/<project>/<session_id>/tasks/<task_id>.output`. This module tails
// that file and sends each new part as
//   { "type": "_puppeteer_task_output", task_id, tool_use_id, text, skipped? }
// which the app shows in the Bash card and nowhere else: never logged, never
// sent to the model or the remote stream.
//
// Strictly read-only (stat / lstat / readdir / open for reading / read / close)
// and best effort: a missing file, a changed layout, a symlink or any read error
// stops that one tail quietly (one debug line, no file text, no path), and the
// card falls back to the final result as before. Off on Windows.

import { constants as fsConstants } from 'node:fs'
import * as fsPromises from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

// The ids are joined into a path: nothing that could climb out of the root.
export const SAFE_ID = /^[A-Za-z0-9_-]+$/

// Where the CLI keeps its task files, or null when the feature is off.
// macOS: /tmp/claude-<uid> (the CLI ignores launchd's TMPDIR there).
// Linux: <TMPDIR or os.tmpdir()>/claude-<uid>. CLAUDE_CODE_TMPDIR wins as-is.
export function taskOutputRoot(env, platform, uid) {
  if (platform === 'win32' || typeof uid !== 'number') return null
  if (env.CLAUDE_CODE_TMPDIR) return env.CLAUDE_CODE_TMPDIR
  if (platform === 'darwin') return `/tmp/claude-${uid}`
  return join(env.TMPDIR || tmpdir(), `claude-${uid}`)
}

// The CLI's project directory name: the cwd with every character that is not
// a letter or a digit turned into `-`.
export function projectSegment(cwd) {
  return String(cwd).replace(/[^A-Za-z0-9]/g, '-')
}

// O_NOFOLLOW where the OS has it: a file swapped for a symlink after the lstat
// still is not followed.
const READ_FLAGS = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0)

// Decoding can grow a read (each bad byte becomes a 3-byte U+FFFD, a read that
// starts mid-character begins with one) and the app drops a part over maxRead
// UTF-8 bytes: the last ≤ max bytes of `text`, cut on a character boundary,
// or null when it already fits.
export function lastBytes(text, max) {
  if (Buffer.byteLength(text, 'utf8') <= max) return null
  const bytes = Buffer.from(text, 'utf8')
  let start = bytes.length - max
  while (start < bytes.length && (bytes[start] & 0xc0) === 0x80) start++
  return bytes.subarray(start).toString('utf8')
}

export function createTaskOutputTail({
  send,
  cwd,
  env = process.env,
  platform = process.platform,
  uid = process.getuid?.(),
  root = taskOutputRoot(env, platform, uid),
  fs = fsPromises,
  timers = { setInterval, clearInterval },
  maxTails = 8,
  findTries = 40,
  intervalMs = 250,
  maxRead = 262_144,
} = {}) {
  const tails = new Map() // task_id → tail
  const segment = projectSegment(cwd)
  // CLAUDE_CODE_TMPDIR may be the root itself or its parent (not settled).
  const roots = root ? [root, ...(env.CLAUDE_CODE_TMPDIR ? [join(root, `claude-${uid}`)] : [])] : []
  let timer = null

  const size = () => tails.size

  function stop(taskId) {
    tails.delete(taskId)
    if (tails.size === 0 && timer) {
      timers.clearInterval(timer)
      timer = null
    }
  }

  function fail(tail, reason) {
    if (tails.get(tail.taskId) !== tail) return
    stop(tail.taskId)
    send({ type: '_puppeteer_log', level: 'debug', text: `live output of task ${tail.taskId} not shown (${reason})` })
  }

  function start(message) {
    const { task_id: taskId, session_id: sessionId, tool_use_id: toolUseId } = message
    if (message.task_type !== 'local_bash') return
    if (typeof taskId !== 'string' || !SAFE_ID.test(taskId)) return
    if (typeof sessionId !== 'string' || !SAFE_ID.test(sessionId)) return
    if (typeof toolUseId !== 'string' || !toolUseId) return
    if (tails.has(taskId) || tails.size >= maxTails) return
    tails.set(taskId, {
      taskId,
      toolUseId,
      sessionId,
      background: message.is_backgrounded === true,
      path: null,
      tries: 0,
      offset: 0,
      busy: false,
      decoder: new TextDecoder('utf-8'),
    })
    if (!timer) {
      timer = timers.setInterval(() => { void tick() }, intervalMs)
      timer?.unref?.()
    }
  }

  function observe(message) {
    if (!root || !message || typeof message !== 'object') return
    if (message.type === 'system' && message.subtype === 'task_started') return start(message)
    if (message.type === 'system' && message.subtype === 'task_notification') {
      if (typeof message.task_id === 'string') stop(message.task_id)
      return
    }
    // A background command's tool result comes back at once while it still
    // runs: only a foreground tail ends with its result or the turn's.
    if (message.type === 'result') {
      for (const tail of [...tails.values()]) if (!tail.background) stop(tail.taskId)
      return
    }
    const content = message.type === 'user' ? message.message?.content : null
    if (!Array.isArray(content)) return
    for (const block of content) {
      if (block?.type !== 'tool_result') continue
      for (const tail of [...tails.values()]) {
        if (!tail.background && tail.toolUseId === block.tool_use_id) stop(tail.taskId)
      }
    }
  }

  const isPresent = (path) => fs.stat(path).then(() => true, () => false)

  // Only a root that is our own real folder and that nobody else can write to:
  // on a shared host another user could create it first (or a folder in it)
  // and plant a fake output file. Windows has no uid and the feature is off
  // there (its tests run without one).
  async function isPrivateRoot(path) {
    if (typeof uid !== 'number') return true
    const st = await fs.lstat(path).catch(() => null)
    return !!st && st.isDirectory() && st.uid === uid && (st.mode & 0o022) === 0
  }

  async function locate(tail) {
    const name = join(tail.sessionId, 'tasks', `${tail.taskId}.output`)
    for (const r of roots) {
      if (!(await isPrivateRoot(r))) continue
      if (await isPresent(join(r, segment))) {
        const path = join(r, segment, name)
        if (await isPresent(path)) return path
        continue
      }
      // A cwd the CLI encodes another way (very long, non-ASCII): look in every project.
      const dirs = await fs.readdir(r).catch(() => [])
      for (const dir of dirs) {
        const path = join(r, String(dir), name)
        if (await isPresent(path)) return path
      }
    }
    return null
  }

  async function readNew(tail) {
    const st = await fs.lstat(tail.path)
    if (st.isSymbolicLink() || !st.isFile()) return fail(tail, 'not a regular file')
    if (st.size < tail.offset) {
      tail.offset = 0
      tail.decoder = new TextDecoder('utf-8')
    }
    let from = tail.offset
    let skipped = false
    if (st.size - from > maxRead) {
      from = st.size - maxRead
      skipped = true
      tail.decoder = new TextDecoder('utf-8')
    }
    const length = st.size - from
    if (length <= 0) return
    const handle = await fs.open(tail.path, READ_FLAGS)
    let bytesRead = 0
    const buffer = Buffer.alloc(length)
    try {
      ;({ bytesRead } = await handle.read(buffer, 0, length, from))
    } finally {
      await handle.close()
    }
    tail.offset = from + bytesRead
    let text = tail.decoder.decode(buffer.subarray(0, bytesRead), { stream: true })
    // Stopped while reading: the real result has replaced the live block.
    if (!text || tails.get(tail.taskId) !== tail) return
    const cut = lastBytes(text, maxRead)
    if (cut !== null) {
      text = cut
      skipped = true
    }
    send({ type: '_puppeteer_task_output', task_id: tail.taskId, tool_use_id: tail.toolUseId, text, ...(skipped && { skipped: true }) })
  }

  async function step(tail) {
    if (tail.busy) return
    tail.busy = true
    try {
      if (!tail.path) {
        tail.path = await locate(tail)
        if (!tail.path) {
          if (++tail.tries >= findTries) fail(tail, 'file not found')
          return
        }
      }
      await readNew(tail)
    } catch (err) {
      fail(tail, `read failed: ${err?.code || 'error'}`)
    } finally {
      tail.busy = false
    }
  }

  async function tick() {
    await Promise.all([...tails.values()].map(step))
  }

  function close() {
    tails.clear()
    if (timer) timers.clearInterval(timer)
    timer = null
  }

  return { observe, tick, close, size }
}
