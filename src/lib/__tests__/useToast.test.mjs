// Unit tests for composables/useToast.ts: error toasts stay at least 8 s and a
// toast's timer pauses (hover / focus in ToastHost) and resumes with the time left.
// Run: node --test src/lib/__tests__/useToast.test.mjs
import { test, mock } from 'node:test'
import assert from 'node:assert/strict'
import { useToast, ERROR_TOAST_MIN_MS } from '../../composables/useToast.ts'

const { state, toast, dismiss, pause, resume } = useToast()
const alive = (id) => state.items.some((t) => t.id === id)

// Module-level queue: every case runs on fake timers and removes what it made.
function withClock(fn) {
  mock.timers.enable({ apis: ['setTimeout', 'Date'] })
  const made = []
  try {
    fn(made)
  } finally {
    for (const id of made) dismiss(id)
    mock.timers.reset()
  }
}

test('ERROR_TOAST_MIN_MS is 8 s', () => {
  assert.equal(ERROR_TOAST_MIN_MS, 8000)
})

test('an error toast stays 7.999 s and is gone at 8 s', () => {
  withClock((made) => {
    const id = toast.error('x')
    made.push(id)
    mock.timers.tick(7999)
    assert.ok(alive(id))
    mock.timers.tick(1)
    assert.ok(!alive(id))
  })
})

test('a shorter error duration is raised to 8 s', () => {
  withClock((made) => {
    const id = toast.error('x', 3000)
    made.push(id)
    mock.timers.tick(7999)
    assert.ok(alive(id))
    mock.timers.tick(1)
    assert.ok(!alive(id))
  })
})

test('error duration 0 never auto-closes', () => {
  withClock((made) => {
    const id = toast.error('x', 0)
    made.push(id)
    mock.timers.tick(60_000)
    assert.ok(alive(id))
  })
})

test('pause stops the timer; resume runs only the time left', () => {
  withClock((made) => {
    const id = toast.error('x')
    made.push(id)
    mock.timers.tick(5000)
    pause(id)
    mock.timers.tick(10_000)
    assert.ok(alive(id))
    resume(id)
    mock.timers.tick(2999)
    assert.ok(alive(id))
    mock.timers.tick(1)
    assert.ok(!alive(id))
  })
})

test('pause twice and resume without pause are no-ops', () => {
  withClock((made) => {
    const id = toast.error('x')
    made.push(id)
    resume(id)
    mock.timers.tick(4000)
    pause(id)
    mock.timers.tick(1000)
    pause(id)
    resume(id)
    mock.timers.tick(3999)
    assert.ok(alive(id))
    mock.timers.tick(1)
    assert.ok(!alive(id))
    resume(id)
    pause(id)
  })
})

test('success keeps the 2.5 s default', () => {
  withClock((made) => {
    const id = toast.success('ok')
    made.push(id)
    mock.timers.tick(2499)
    assert.ok(alive(id))
    mock.timers.tick(1)
    assert.ok(!alive(id))
  })
})

test('an error toast carries the raw detail; the old call has none', () => {
  withClock((made) => {
    const withDetail = toast.error('a', 8000, undefined, 'raw')
    const plain = toast.error('a')
    made.push(withDetail, plain)
    assert.equal(state.items.find((t) => t.id === withDetail)?.detail, 'raw')
    assert.equal(state.items.find((t) => t.id === plain)?.detail, undefined)
  })
})
