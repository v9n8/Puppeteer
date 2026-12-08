// Unit tests for lib/messageQueue.ts (messages queued while a turn runs, UX-25).
// Run: node --test src/lib/__tests__/messageQueue.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  editQueued,
  emptyQueue,
  enqueue,
  dropDue,
  isDueToSend,
  markTurnEnd,
  onTurnEnd,
  queuedPreview,
  removeQueued,
  requeue,
  sanitizeQueue,
  sendDue,
  setQueuedImages,
  takeQueued,
} from '../messageQueue.ts'

const draft = (text, extra = {}) => ({ text, images: [], files: [], ...extra })

function queueOf(...texts) {
  let q = emptyQueue()
  texts.forEach((t, i) => { q = enqueue(q, `m${i + 1}`, draft(t)) })
  return q
}

test('enqueue: appends in order and copies the draft', () => {
  const d = draft('first', { files: [{ name: 'a.ts', path: '/p/a.ts' }] })
  let q = enqueue(emptyQueue(), 'm1', d)
  q = enqueue(q, 'm2', draft('second'))
  d.files.push({ name: 'b.ts', path: '/p/b.ts' })
  assert.deepEqual(q.items.map((i) => i.id), ['m1', 'm2'])
  assert.equal(q.items[0].draft.files.length, 1)
})

test('enqueue: an empty draft is not queued, attachments alone are', () => {
  const q = emptyQueue()
  assert.equal(enqueue(q, 'm1', draft('   \n')), q)
  const img = { media_type: 'image/png', data: 'AAAA' }
  assert.equal(enqueue(q, 'm2', draft('', { images: [img] })).items.length, 1)
})

test('enqueue: quote text in the draft is kept as typed', () => {
  const q = enqueue(emptyQueue(), 'm1', draft('> quoted line\n\nwhy?'))
  assert.equal(q.items[0].draft.text, '> quoted line\n\nwhy?')
})

test('onTurnEnd: a successful turn sends the head only, the rest wait', () => {
  const r = onTurnEnd(queueOf('a', 'b', 'c'), { status: 'done', overBudget: false })
  assert.equal(r.send.id, 'm1')
  assert.deepEqual(r.queue.items.map((i) => i.id), ['m2', 'm3'])
  assert.equal(r.queue.hold, null)
  const next = onTurnEnd(r.queue, { status: 'done', overBudget: false })
  assert.equal(next.send.id, 'm2')
})

test('onTurnEnd: a failed turn keeps every message and holds', () => {
  const q = queueOf('a', 'b')
  const r = onTurnEnd(q, { status: 'failed', overBudget: false })
  assert.equal(r.send, null)
  assert.deepEqual(r.queue.items, q.items)
  assert.equal(r.queue.hold, 'failed')
})

test('onTurnEnd: a cancelled turn keeps every message and holds', () => {
  const r = onTurnEnd(queueOf('a'), { status: 'cancelled', overBudget: false })
  assert.equal(r.send, null)
  assert.equal(r.queue.items.length, 1)
  assert.equal(r.queue.hold, 'cancelled')
})

test('onTurnEnd: a blocked budget keeps the queue', () => {
  const r = onTurnEnd(queueOf('a', 'b'), { status: 'done', overBudget: true })
  assert.equal(r.send, null)
  assert.equal(r.queue.items.length, 2)
  assert.equal(r.queue.hold, 'budget')
})

test('onTurnEnd: the next successful turn end clears a hold and sends', () => {
  const held = onTurnEnd(queueOf('a', 'b'), { status: 'failed', overBudget: false }).queue
  const r = onTurnEnd(held, { status: 'done', overBudget: false })
  assert.equal(r.send.id, 'm1')
  assert.equal(r.queue.hold, null)
})

test('onTurnEnd: an empty queue sends nothing and drops a stale hold', () => {
  const r = onTurnEnd({ items: [], hold: 'failed' }, { status: 'done', overBudget: false })
  assert.equal(r.send, null)
  assert.deepEqual(r.queue, emptyQueue())
})

test('onTurnEnd: a status that is not a turn end changes nothing', () => {
  const q = queueOf('a')
  const r = onTurnEnd(q, { status: 'running', overBudget: false })
  assert.equal(r.send, null)
  assert.equal(r.queue, q)
})

test('editQueued: changes only that message and keeps its attachments', () => {
  const img = { media_type: 'image/png', data: 'AAAA' }
  let q = enqueue(queueOf('a'), 'm2', draft('b', { images: [img] }))
  q = editQueued(q, 'm2', 'b edited')
  assert.equal(q.items[0].draft.text, 'a')
  assert.equal(q.items[1].draft.text, 'b edited')
  assert.deepEqual(q.items[1].draft.images, [img])
})

test('editQueued: emptying a text-only message removes it', () => {
  const q = editQueued(queueOf('a', 'b'), 'm1', '  ')
  assert.deepEqual(q.items.map((i) => i.id), ['m2'])
})

test('removeQueued: drops one message, keeps the order of the rest', () => {
  const q = removeQueued(queueOf('a', 'b', 'c'), 'm2')
  assert.deepEqual(q.items.map((i) => i.id), ['m1', 'm3'])
})

test('takeQueued: removes the message and clears the hold', () => {
  const held = { ...queueOf('a', 'b'), hold: 'cancelled' }
  const r = takeQueued(held, 'm2')
  assert.equal(r.item.id, 'm2')
  assert.deepEqual(r.queue.items.map((i) => i.id), ['m1'])
  assert.equal(r.queue.hold, null)
  assert.equal(takeQueued(held, 'nope').item, null)
})

test('requeue: an unsent message goes back to the head, held', () => {
  const { queue, send } = onTurnEnd(queueOf('a', 'b'), { status: 'done', overBudget: false })
  const q = requeue(queue, send, 'budget')
  assert.deepEqual(q.items.map((i) => i.id), ['m1', 'm2'])
  assert.equal(q.hold, 'budget')
  assert.equal(requeue(queue, send, null).hold, null)
})

test('sanitizeQueue: round-trips the persisted shape', () => {
  const img = { media_type: 'image/png', data: 'AAAA' }
  const q = { ...enqueue(queueOf('a'), 'm2', draft('', { images: [img] })), hold: 'failed' }
  assert.deepEqual(sanitizeQueue(JSON.parse(JSON.stringify(q))), q)
})

test('sanitizeQueue: drops broken items, duplicates and unknown holds', () => {
  const raw = {
    items: [
      { id: 'm1', draft: { text: 'ok', images: [{ media_type: 1 }], files: 'x' } },
      { id: 'm1', draft: { text: 'duplicate' } },
      { id: '', draft: { text: 'no id' } },
      { id: 'm2', draft: { text: '' } },
      null,
    ],
    hold: 'whatever',
  }
  assert.deepEqual(sanitizeQueue(raw), {
    items: [{ id: 'm1', draft: { text: 'ok', images: [], files: [] } }],
    hold: null,
  })
  assert.equal(sanitizeQueue({ items: [] }), null)
  assert.equal(sanitizeQueue('junk'), null)
})

test('queuedPreview: first typed line, else the quoted text', () => {
  const item = (text) => ({ id: 'm', draft: draft(text) })
  assert.equal(queuedPreview(item('> source\n\nwhy is this?\nmore')), 'why is this?')
  assert.equal(queuedPreview(item('> only a quote\n>\n> second')), 'only a quote')
  assert.equal(queuedPreview(item('')), '')
})

// ── Structured quotes ride along (UX-29) ────────────────────────────────────
const quote = { id: 'q1', kind: 'entry', excerpt: 'the cat', run_id: 'r1', source_entry_id: 'msg_1', block_index: 0, start: 4, end: 11 }

test('a queued draft keeps its quote cards, as a copy', () => {
  const quotes = [{ ...quote }]
  const q = enqueue(emptyQueue(), 'a', draft('why?', { quotes }))
  assert.deepEqual(q.items[0].draft.quotes, [quote])
  quotes[0].excerpt = 'changed later'
  assert.equal(q.items[0].draft.quotes[0].excerpt, 'the cat')
})

test('a draft that is only a quote is a message; its chip shows the quote', () => {
  const q = enqueue(emptyQueue(), 'a', draft('', { quotes: [quote] }))
  assert.equal(q.items.length, 1)
  assert.equal(queuedPreview(q.items[0]), 'the cat')
  // Editing the text away keeps it: the quote is still there to send.
  assert.equal(editQueued(q, 'a', '').items.length, 1)
})

test('sanitizeQueue: quotes survive a reload, malformed ones are dropped', () => {
  const stored = JSON.parse(JSON.stringify({
    items: [{ id: 'a', draft: draft('hi', { quotes: [quote, { id: 'bad', kind: 'entry', excerpt: 'x' }] }) }],
  }))
  assert.deepEqual(sanitizeQueue(stored).items[0].draft.quotes, [quote])
  // No quotes: the draft keeps its old shape.
  const plain = sanitizeQueue({ items: [{ id: 'b', draft: draft('hi') }] })
  assert.deepEqual(plain.items[0].draft, draft('hi'))
})

// A turn that ends while its run is not on screen: the main window marks the
// queue due (or holds it); the composer sends once the run is shown again.

test('markTurnEnd: a successful turn end marks the queue due and keeps every message', () => {
  const q = queueOf('a', 'b')
  const marked = markTurnEnd(q, 'done')
  assert.equal(marked.due, true)
  assert.equal(marked.hold, null)
  assert.deepEqual(marked.items, q.items)
})

test('markTurnEnd: a successful turn end answers an earlier hold, as at a turn end on screen', () => {
  const held = onTurnEnd(queueOf('a'), { status: 'failed', overBudget: false }).queue
  const marked = markTurnEnd(held, 'done')
  assert.equal(marked.due, true)
  assert.equal(marked.hold, null)
})

test('markTurnEnd: a failed or cancelled turn end holds the queue and is never due', () => {
  for (const status of ['failed', 'cancelled']) {
    const dueBefore = markTurnEnd(queueOf('a'), 'done')
    const marked = markTurnEnd(dueBefore, status)
    assert.equal(marked.hold, status)
    assert.ok(!marked.due, `${status} clears the due mark`)
    assert.equal(sendDue(marked, false).send, null, `${status}: nothing is sent when the run is shown`)
  }
})

test('markTurnEnd: an empty queue or a status that is not a turn end changes nothing', () => {
  const empty = emptyQueue()
  assert.equal(markTurnEnd(empty, 'done'), empty)
  const q = queueOf('a')
  assert.equal(markTurnEnd(q, 'running'), q)
})

test('sendDue: a due queue sends its head once, then the mark is gone', () => {
  const marked = markTurnEnd(queueOf('a', 'b'), 'done')
  const first = sendDue(marked, false)
  assert.equal(first.send.id, 'm1')
  assert.deepEqual(first.queue.items.map((i) => i.id), ['m2'])
  assert.ok(!first.queue.due)
  const again = sendDue(first.queue, false)
  assert.equal(again.send, null, 'one send per turn end')
  assert.equal(again.queue, first.queue)
})

test('sendDue: a queue that is not due sends nothing', () => {
  const q = queueOf('a')
  const r = sendDue(q, false)
  assert.equal(r.send, null)
  assert.equal(r.queue, q)
})

test('sendDue: a blocked budget holds the queue and spends the mark', () => {
  const r = sendDue(markTurnEnd(queueOf('a'), 'done'), true)
  assert.equal(r.send, null)
  assert.equal(r.queue.hold, 'budget')
  assert.ok(!r.queue.due)
  assert.equal(r.queue.items.length, 1)
})

test('a turn end sent on screen spends a due mark too', () => {
  const r = onTurnEnd(markTurnEnd(queueOf('a', 'b'), 'done'), { status: 'done', overBudget: false })
  assert.equal(r.send.id, 'm1')
  assert.ok(!r.queue.due)
})

test('takeQueued: a message sent by hand spends the due mark', () => {
  const r = takeQueued(markTurnEnd(queueOf('a', 'b'), 'done'), 'm1')
  assert.ok(!r.queue.due)
})

test('editing, removing or adding a message keeps the due mark', () => {
  const marked = markTurnEnd(queueOf('a', 'b'), 'done')
  assert.equal(editQueued(marked, 'm1', 'a2').due, true)
  assert.equal(removeQueued(marked, 'm1').due, true)
  assert.equal(enqueue(marked, 'm3', draft('c')).due, true)
})

test('sanitizeQueue: the due mark survives a reload; anything but true is dropped', () => {
  const marked = markTurnEnd(queueOf('a'), 'done')
  assert.deepEqual(sanitizeQueue(JSON.parse(JSON.stringify(marked))), marked)
  assert.ok(!('due' in sanitizeQueue({ ...queueOf('a'), due: 'yes' })))
})

test('dropDue: the mark goes, the messages and the hold stay; an unmarked queue is returned as is', () => {
  const marked = markTurnEnd(queueOf('a', 'b'), 'done')
  assert.deepEqual(dropDue(marked), { items: marked.items, hold: null })
  const unmarked = queueOf('a')
  assert.equal(dropDue(unmarked), unmarked)
})

test('isDueToSend: only a due queue with messages, no hold and no turn running', () => {
  const due = markTurnEnd(queueOf('a'), 'done')
  assert.equal(isDueToSend(due, false), true)
  assert.equal(isDueToSend(due, true), false, 'a turn runs: wait for it')
  assert.equal(isDueToSend(queueOf('a'), false), false, 'not due')
  assert.equal(isDueToSend({ ...due, hold: 'budget' }, false), false, 'held')
  assert.equal(isDueToSend({ ...due, items: [] }, false), false, 'nothing queued')
})

test('a returned steer holds the queue through every turn end until the user sends it', () => {
  const q = requeue(queueOf('second'), { id: 's', draft: draft('steer') }, 'steer')
  for (const status of ['done', 'failed', 'cancelled']) {
    assert.deepEqual(onTurnEnd(q, { status, overBudget: false }), { queue: q, send: null })
    assert.equal(markTurnEnd(q, status), q)
  }
  assert.deepEqual(sendDue({ ...q, due: true }, false).send, null)
  assert.equal(isDueToSend({ ...q, due: true }, false), false)
  const { queue, item } = takeQueued(q, 's')
  assert.equal(item.draft.text, 'steer')
  assert.equal(queue.hold, null)
})

test('dropping the returned steer lifts its hold; dropping another chip keeps it', () => {
  const q = requeue(queueOf('a', 'b'), { id: 's', draft: draft('steer') }, 'steer')
  assert.equal(removeQueued(q, 'm1').hold, 'steer')
  assert.equal(editQueued(q, 'm2', ' ').hold, 'steer')
  const dropped = removeQueued(q, 's')
  assert.equal(dropped.hold, null)
  assert.equal(onTurnEnd(dropped, { status: 'done', overBudget: false }).send.id, 'm1')
  assert.equal(editQueued(q, 's', '').hold, null, 'emptied by an edit')
  assert.equal(editQueued(q, 's', 'steer 2').hold, 'steer', 'edited, still there')
  const failed = requeue(queueOf('a', 'b'), { id: 'f', draft: draft('f') }, 'failed')
  assert.equal(removeQueued(failed, 'f').hold, 'failed', 'other holds wait for a turn end')
})

// run:done can mark the queue due while the steer still waits for its verdict;
// the return then holds a due queue. Dropping the returned chip must not send
// the next one at once: it waits for a turn end, as when run:done came later.
test('dropping the returned steer spends a due mark set before the return', () => {
  const q = requeue(markTurnEnd(queueOf('a'), 'done'), { id: 's', draft: draft('steer') }, 'steer')
  for (const lifted of [removeQueued(q, 's'), editQueued(q, 's', ' ')]) {
    assert.equal(lifted.hold, null)
    assert.ok(!lifted.due)
    assert.equal(isDueToSend(lifted, false), false)
  }
  assert.equal(removeQueued(q, 'm1').due, true, 'the steer stays: the hold and the mark wait')
})

test('setQueuedImages: swaps only that message\'s images, in place; a message gone is left alone', () => {
  const saved = [{ media_type: 'image/png', path: '/p/1.png' }]
  const q = requeue(editQueued(queueOf('a', 'b'), 'm2', 'b edited'), { id: 's', draft: draft('s') }, 'steer')
  const next = setQueuedImages(q, 'm2', saved)
  assert.deepEqual(next.items.map((i) => [i.id, i.draft.text, i.draft.images]), [['s', 's', []], ['m1', 'a', []], ['m2', 'b edited', saved]])
  assert.equal(next.hold, 'steer')
  assert.equal(setQueuedImages(q, 'gone', saved), q)
})

test('sanitizeQueue: a steer hold survives a reload', () => {
  const q = requeue(queueOf('a'), { id: 's', draft: draft('steer') }, 'steer')
  assert.equal(sanitizeQueue(JSON.parse(JSON.stringify(q))).hold, 'steer')
})
