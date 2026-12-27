// Tests for the relay client (AU-07): frame coding and `exec` against a fake
// broker on a Unix socket (a named pipe on Windows).
// Run with: node --test sidecar-proxy/relay.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import fs from 'node:fs'
import { EventEmitter } from 'node:events'
import { PassThrough, Readable } from 'node:stream'
import { FRAME, MAX_PAYLOAD, encodeFrame, encodeData, FrameDecoder, exec, signalExitCode } from './relay.mjs'

test('encodeFrame: type, u32 BE length, payload', () => {
  assert.deepEqual([...encodeFrame(FRAME.SIGNAL, 'TERM')], [0x03, 0, 0, 0, 4, 84, 69, 82, 77])
  assert.deepEqual([...encodeFrame(FRAME.STDIN_EOF)], [0x02, 0, 0, 0, 0])
  const frames = encodeData(FRAME.STDIN, Buffer.alloc(MAX_PAYLOAD * 2 + 1))
  assert.deepEqual(frames.map((f) => f.length - 5), [MAX_PAYLOAD, MAX_PAYLOAD, 1])
})

test('FrameDecoder: partial input, several frames per chunk', () => {
  const wire = Buffer.concat([encodeFrame(FRAME.STDOUT, 'ab'), encodeFrame(FRAME.EXIT, '{"code":0,"signal":null}')])
  const d = new FrameDecoder()
  const got = []
  for (const b of wire) got.push(...d.push(Buffer.from([b])))
  assert.deepEqual(got.map((f) => [f.type, f.payload.toString()]), [[FRAME.STDOUT, 'ab'], [FRAME.EXIT, '{"code":0,"signal":null}']])
})

test('FrameDecoder: client frame types and oversize lengths are refused', () => {
  assert.throws(() => new FrameDecoder().push(Buffer.from([FRAME.STDIN])), /unknown relay frame/)
  const head = Buffer.alloc(5)
  head[0] = FRAME.STDOUT
  head.writeUInt32BE(MAX_PAYLOAD + 1, 1)
  assert.throws(() => new FrameDecoder().push(head), /too long/)
})

test('signalExitCode: 128 + n for a signal name or `SIG<n>`, 1 for an unknown name, null for none', () => {
  assert.equal(signalExitCode('SIGTERM'), 143)
  assert.equal(signalExitCode('SIGINT'), 130)
  assert.equal(signalExitCode('SIGHUP'), 129)
  assert.equal(signalExitCode('SIGKILL'), 137)
  assert.equal(signalExitCode('SIG11'), 139)
  assert.equal(signalExitCode('SIGBOGUS'), 1)
  for (const none of [null, undefined, '']) assert.equal(signalExitCode(none), null)
})

/** A fake broker; `onConn(socket, requestLine, rest)` drives each connection. */
async function fakeBroker(onConn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-relay-'))
  const endpoint = process.platform === 'win32' ? `\\\\.\\pipe\\${path.basename(dir)}` : path.join(dir, 'b.sock')
  const server = net.createServer((c) => {
    let buf = Buffer.alloc(0)
    let started = false
    c.on('error', () => {})
    c.on('data', (d) => {
      buf = Buffer.concat([buf, d])
      if (started) return c.emit('frames', buf)
      const nl = buf.indexOf(0x0a)
      if (nl < 0) return
      started = true
      const line = JSON.parse(buf.subarray(0, nl).toString())
      buf = buf.subarray(nl + 1)
      onConn(c, line, () => buf)
    })
  })
  await new Promise((r) => server.listen(endpoint, r))
  return { endpoint, close: () => new Promise((r) => { server.close(r); fs.rmSync(dir, { recursive: true, force: true }) }) }
}

const sink = () => {
  const s = new PassThrough()
  s.text = ''
  s.on('data', (d) => { s.text += d })
  return s
}

test('exec: a deny resolves with the decision and sends nothing more', async () => {
  let afterDecision = null
  const b = await fakeBroker((c, line, rest) => {
    assert.equal(line.op, 'exec')
    c.write('{"decision":"deny","reason":"no"}\n')
    setTimeout(() => { afterDecision = rest().length; c.end() }, 50)
  })
  try {
    const res = await exec(b.endpoint, { op: 'exec', tool: 'gh' }, { stdin: Readable.from([Buffer.from('x')]), stdout: sink(), stderr: sink(), signals: null })
    assert.deepEqual(res, { decision: 'deny', reason: 'no' })
    await new Promise((r) => setTimeout(r, 80))
    assert.equal(afterDecision, 0, 'stdin is never read before allow')
  } finally {
    await b.close()
  }
})

test('exec: stdin goes out as frames then EOF; output and exit come back', async () => {
  const input = Buffer.alloc(MAX_PAYLOAD + 10, 0x7a)
  const b = await fakeBroker((c) => {
    c.write('{"decision":"allow","azure":true}\n')
    c.on('frames', (buf) => {
      const eof = Buffer.from([FRAME.STDIN_EOF, 0, 0, 0, 0])
      if (!buf.subarray(-5).equals(eof)) return
      // Echo the stdin bytes back as stdout, then exit.
      const data = []
      let i = 0
      while (i < buf.length - 5) {
        const len = buf.readUInt32BE(i + 1)
        assert.equal(buf[i], FRAME.STDIN)
        data.push(buf.subarray(i + 5, i + 5 + len))
        i += 5 + len
      }
      // An idle relay's heartbeat: an empty stdout frame.
      c.write(encodeFrame(FRAME.STDOUT))
      for (const f of encodeData(FRAME.STDOUT, Buffer.concat(data))) c.write(f)
      c.write(encodeFrame(FRAME.STDERR, 'warn'))
      c.end(encodeFrame(FRAME.EXIT, '{"code":5,"signal":null}'))
    })
  })
  try {
    const stdout = sink()
    const stderr = sink()
    const seenStderr = []
    let decided = null
    const res = await exec(b.endpoint, { op: 'exec' }, {
      stdin: Readable.from([input]),
      stdout,
      stderr,
      signals: null,
      onDecision: (d) => { decided = d },
      onStderr: (c) => seenStderr.push(c.toString()),
    })
    assert.deepEqual(decided, { decision: 'allow', azure: true })
    assert.deepEqual(res.exit, { code: 5, signal: null })
    assert.equal(stdout.text, input.toString())
    assert.equal(stderr.text, 'warn')
    assert.deepEqual(seenStderr, ['warn'])
  } finally {
    await b.close()
  }
})

test('exec: a signal is forwarded as a frame; a spawn failure resolves', async () => {
  const signals = new EventEmitter()
  const b = await fakeBroker((c) => {
    c.write('{"decision":"allow"}\n')
    c.on('frames', (buf) => {
      const sig = encodeFrame(FRAME.SIGNAL, 'TERM')
      if (buf.includes(sig)) c.end(encodeFrame(FRAME.SPAWN_FAILED, 'exec_failed'))
    })
    setTimeout(() => signals.emit('SIGTERM'), 30)
  })
  try {
    const res = await exec(b.endpoint, { op: 'exec' }, { stdin: null, stdout: sink(), stderr: sink(), signals })
    assert.equal(res.failure, 'exec_failed')
    assert.equal(signals.listenerCount('SIGTERM'), 0, 'handlers are removed at the end')
  } finally {
    await b.close()
  }
})

test('exec: the broker closing before the exit frame, or not there at all, rejects', async () => {
  const b = await fakeBroker((c) => {
    c.write('{"decision":"allow"}\n')
    c.end(encodeFrame(FRAME.STDOUT, 'partial'))
  })
  try {
    await assert.rejects(exec(b.endpoint, { op: 'exec' }, { stdin: null, stdout: sink(), stderr: sink(), signals: null }), /closed/)
  } finally {
    await b.close()
  }
  const missing = process.platform === 'win32' ? '\\\\.\\pipe\\puppeteer-relay-missing' : path.join(os.tmpdir(), 'puppeteer-relay-missing.sock')
  await assert.rejects(exec(missing, { op: 'exec' }, { stdin: null, stdout: sink(), stderr: sink(), signals: null }))
})

test('exec: a full stdout keeps one drain listener however many frames it refuses', async () => {
  let broker = null
  const b = await fakeBroker((c) => {
    broker = c
    const frames = Array.from({ length: 20 }, (_, i) => encodeFrame(FRAME.STDOUT, `f${i}`))
    c.write(Buffer.concat([Buffer.from('{"decision":"allow"}\n'), ...frames]))
  })
  // A stdout that is always full: every write asks the relay to wait for drain.
  const stdout = new EventEmitter()
  stdout.writes = 0
  stdout.write = () => { stdout.writes++; return false }
  const running = exec(b.endpoint, { op: 'exec' }, { stdin: null, stdout, stderr: sink(), signals: null })
  try {
    for (let i = 0; i < 50 && stdout.writes < 20; i++) await new Promise((r) => setTimeout(r, 20))
    assert.ok(stdout.writes >= 2, `several frames reached stdout (got ${stdout.writes})`)
    assert.ok(stdout.listenerCount('drain') <= 1, `drain listeners: ${stdout.listenerCount('drain')}`)
    stdout.emit('drain')
    broker.end(encodeFrame(FRAME.EXIT, '{"code":0,"signal":null}'))
    const res = await running
    assert.deepEqual(res.exit, { code: 0, signal: null })
  } finally {
    // A failed check leaves the relay paused: close its connection so the test ends.
    broker?.destroy()
    await running.catch(() => {})
    await b.close()
  }
})

test('exec: with stdout and stderr both full, reading resumes only after both drain', async () => {
  let broker = null
  const b = await fakeBroker((c) => {
    broker = c
    c.write(Buffer.concat([Buffer.from('{"decision":"allow"}\n'), encodeFrame(FRAME.STDOUT, 'o'), encodeFrame(FRAME.STDERR, 'e')]))
  })
  // Streams that are always full: every write asks the relay to wait for drain.
  const full = () => {
    const s = new EventEmitter()
    s.got = []
    s.write = (d) => { s.got.push(d.toString()); return false }
    return s
  }
  const stdout = full()
  const stderr = full()
  const running = exec(b.endpoint, { op: 'exec' }, { stdin: null, stdout, stderr, signals: null })
  const tick = (ms) => new Promise((r) => setTimeout(r, ms))
  try {
    for (let i = 0; i < 50 && stderr.got.length < 1; i++) await tick(20)
    assert.deepEqual([stdout.got, stderr.got], [['o'], ['e']])
    broker.write(encodeFrame(FRAME.STDOUT, 'later'))
    await tick(50)
    stdout.emit('drain')
    await tick(100)
    assert.deepEqual(stdout.got, ['o'], 'stderr is still full: the socket stays paused')
    stderr.emit('drain')
    for (let i = 0; i < 50 && stdout.got.length < 2; i++) await tick(20)
    assert.deepEqual(stdout.got, ['o', 'later'], 'both drained: the socket resumes')
    stdout.emit('drain')
    broker.end(encodeFrame(FRAME.EXIT, '{"code":0,"signal":null}'))
    const res = await running
    assert.deepEqual(res.exit, { code: 0, signal: null })
  } finally {
    // A failed check can leave the relay paused: close its connection so the test ends.
    broker?.destroy()
    await running.catch(() => {})
    await b.close()
  }
})
