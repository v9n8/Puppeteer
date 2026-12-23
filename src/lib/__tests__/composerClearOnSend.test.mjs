// HD-19: the composer empties as soon as a message is taken, not after the
// resume + send (which once took up to a minute), and a failed send puts the
// text back unless the user has started a new one.
// Run: node --test src/lib/__tests__/composerClearOnSend.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = readFileSync(new URL('../../components/sessions/useRunComposer.ts', import.meta.url), 'utf8')
const start = src.indexOf('async function handleSendFollowUp(')
const body = src.slice(start, src.indexOf('\n  }\n', start))

test('the input is cleared inside take, before the send finishes', () => {
  const take = body.slice(body.indexOf('const take = () => {'), body.indexOf('const result = await sendMessage('))
  assert.match(take, /followUpInput\.value = ''/)
  // Kept as `taken` too: a steer that comes back unsent is given back whole.
  assert.match(take, /return \(taken = \{ text, images: takePendingImages\(\)/)
  // Nothing else clears it once the send is done.
  assert.equal(body.match(/followUpInput\.value = ''/g).length, 1)
})

test('a failed send restores the draft only into an empty input', () => {
  // Read before `take` clears it; a synced session's send (Fork and send) takes it the same way.
  assert.match(body, /const draft = followUpInput\.value\n\s+const take = \(\) => \{[\s\S]*?\n\s+const result = await sendMessage\(id, take, steer[,)]/)
  assert.match(body, /else if \(result === 'failed' && !followUpInput\.value\) \{[^}]*followUpInput\.value = draft/)
})

test('a declined send never takes the message, so the input stays as typed', () => {
  // sendMessage returns 'declined' before calling take().
  const send = src.slice(src.indexOf('async function sendMessage('))
  const declined = send.indexOf("return 'declined'")
  assert.ok(declined > 0 && declined < send.indexOf('take()'), 'take() must come after the budget check')
  assert.doesNotMatch(body, /result === 'declined'/)
})
