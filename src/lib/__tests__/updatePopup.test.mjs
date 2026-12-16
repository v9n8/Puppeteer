// Unit tests for lib/updatePopup.ts (when the update dialog opens, what it shows
// and offers). The wire examples are the canonical wire shapes, copied
// verbatim; the Rust serialization test in commands/updates/flow_tests.rs checks the same strings.
// Run: node --test src/lib/__tests__/updatePopup.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { acceptState, dialogButtons, dialogMode, nextFocusIndex, remindKey, shouldAutoOpen, stateVersion } from '../updatePopup.ts'
import { INITIAL_STATE, parseUpdateState } from '../updateStatus.ts'

const WIRE = {
  idle: '{"seq":0,"phase":"idle"}',
  available:
    '{"seq":3,"phase":"available","version":"2.4.0","current_version":"2.3.0","notes":{"date":"2026-12-20","items":[{"kind":"fixed","en":"A","vi":"B"}]},"skipped":false}',
  downloading: '{"seq":4,"phase":"downloading","version":"2.4.0","received":1048576,"total":52428800}',
  downloaded: '{"seq":5,"phase":"downloaded","version":"2.4.0"}',
  installedPending: '{"seq":6,"phase":"installed_pending_restart","version":"2.4.0"}',
  error: '{"seq":7,"phase":"error","version":"2.4.0","stage":"installer_launch","message":"…","staged":true}',
}
const state = (name, over = {}) => ({ ...parseUpdateState(JSON.parse(WIRE[name])), ...over })

test('dialogMode: one dialog, a mode per backend phase; nothing for the quiet phases', () => {
  assert.equal(dialogMode(state('idle')), null)
  assert.equal(dialogMode({ seq: 1, phase: 'up_to_date' }), null)
  assert.equal(dialogMode({ seq: 1, phase: 'unsupported' }), null)
  assert.equal(dialogMode(state('available')), 'offer')
  assert.equal(dialogMode(state('downloading')), 'downloading')
  assert.equal(dialogMode({ seq: 1, phase: 'installing', version: '2.4.0' }), 'installing')
  assert.equal(dialogMode(state('downloaded')), 'downloaded')
  assert.equal(dialogMode(state('installedPending')), 'installed')
  assert.equal(dialogMode(state('error')), 'error')
})

test('stateVersion: the version a state is about, null when it has none', () => {
  assert.equal(stateVersion(state('available')), '2.4.0')
  assert.equal(stateVersion(state('error')), '2.4.0')
  assert.equal(stateVersion(state('error', { version: null })), null)
  assert.equal(stateVersion(state('idle')), null)
})

const closed = { reminded: new Set(), dialogOpen: false, modalOpen: false }
const auto = (name, over = {}, stateOver = {}) => shouldAutoOpen({ state: state(name, stateOver), ...closed, ...over })

test('shouldAutoOpen: a new offer opens the dialog', () => {
  assert.equal(auto('available'), true)
})

test('shouldAutoOpen: progress and errors never open it; the quiet phases neither', () => {
  for (const name of ['idle', 'downloading', 'error']) assert.equal(auto(name), false, name)
  assert.equal(shouldAutoOpen({ state: { seq: 1, phase: 'installing', version: '2.4.0' }, ...closed }), false)
  assert.equal(shouldAutoOpen({ state: { seq: 1, phase: 'up_to_date' }, ...closed }), false)
})

test('shouldAutoOpen: a completed update opens the finish popup, Windows "Downloaded" and POSIX "Installed"', () => {
  assert.equal(auto('installedPending'), true)
  assert.equal(auto('downloaded'), true)
})

test('shouldAutoOpen: not a skipped version; a newer one shows', () => {
  assert.equal(auto('available', {}, { skipped: true }), false)
  assert.equal(auto('available', {}, { skipped: false, version: '2.5.0' }), true)
})

test('remindKey: the offer, the Downloaded popup and the Installed popup of a version are remembered apart', () => {
  assert.equal(remindKey(state('available')), 'offer:2.4.0')
  assert.equal(remindKey(state('downloaded')), 'downloaded:2.4.0')
  assert.equal(remindKey(state('installedPending')), 'installed:2.4.0')
  assert.equal(remindKey(state('downloading')), 'offer:2.4.0', 'closed in progress counts as closing the offer')
  assert.equal(remindKey(state('error')), 'offer:2.4.0')
  assert.equal(remindKey(state('error', { version: null })), null)
  assert.equal(remindKey(state('idle')), null)
})

test('shouldAutoOpen: not a version the user was reminded for in this run, but a newer one', () => {
  const reminded = new Set(['offer:2.4.0'])
  assert.equal(auto('available', { reminded }), false)
  assert.equal(auto('available', { reminded }, { version: '2.5.0' }), true)
})

test('shouldAutoOpen: Later on the finish popup keeps it closed for that version in this run', () => {
  const reminded = new Set([remindKey(state('installedPending'))])
  assert.equal(auto('installedPending', { reminded }), false, 'the same version again')
  assert.equal(auto('installedPending', { reminded }, { version: '2.5.0' }), true, 'a fresh transition for another version')
  const windows = new Set([remindKey(state('downloaded'))])
  assert.equal(auto('downloaded', { reminded: windows }), false)
})

test('shouldAutoOpen: Remind me later on the offer, or a close during the download, does not hide the finish popup', () => {
  const reminded = new Set(['offer:2.4.0'])
  assert.equal(auto('installedPending', { reminded }), true)
  assert.equal(auto('downloaded', { reminded }), true)
})

test('shouldAutoOpen: not while the dialog is open nor behind another dialog, which it waits for', () => {
  for (const name of ['available', 'installedPending', 'downloaded']) {
    assert.equal(auto(name, { dialogOpen: true }), false, name)
    assert.equal(auto(name, { modalOpen: true }), false, name)
    // The wait ends with the other dialog: the next evaluation opens it.
    assert.equal(auto(name, { modalOpen: false }), true, name)
  }
})

test('acceptState: the newer seq wins, a late or repeated one is dropped', () => {
  const s3 = state('available')
  const s5 = state('downloaded')
  assert.equal(acceptState(INITIAL_STATE, state('idle')).seq, 0, 'the first answer, seq 0, is taken')
  assert.equal(acceptState(s3, s5), s5)
  assert.equal(acceptState(s5, s3), s5)
  assert.equal(acceptState(s5, { ...s5 }), s5)
  assert.equal(acceptState(s5, state('error')).phase, 'error')
})

const ids = (buttons) => buttons.map((b) => b.id)
const primary = (buttons) => buttons.filter((b) => b.primary).map((b) => b.id)

test('dialogButtons: the offer has Update now, Remind me later and Skip this version, Update now primary', () => {
  const buttons = dialogButtons('offer', false)
  assert.deepEqual(ids(buttons).sort(), ['remind', 'skip', 'update'])
  assert.deepEqual(primary(buttons), ['update'])
  assert.ok(buttons.every((b) => !b.disabled && !b.busy))
})

test('dialogButtons: no button works while the update runs or a command is in flight', () => {
  for (const mode of ['downloading', 'installing']) {
    const buttons = dialogButtons(mode, false)
    assert.ok(buttons.every((b) => b.disabled), mode)
    assert.deepEqual(buttons.filter((b) => b.busy).map((b) => b.id), ['update'])
  }
  const offer = dialogButtons('offer', true)
  assert.ok(offer.every((b) => b.disabled))
  assert.ok(offer.every((b) => !b.busy))
})

test('dialogButtons: Windows finish, POSIX finish and error each have Later beside their one primary', () => {
  assert.deepEqual(ids(dialogButtons('downloaded', false)), ['later', 'install_reopen'])
  assert.deepEqual(primary(dialogButtons('downloaded', false)), ['install_reopen'])
  assert.deepEqual(ids(dialogButtons('installed', false)), ['later', 'restart'])
  assert.deepEqual(primary(dialogButtons('installed', false)), ['restart'])
  assert.deepEqual(ids(dialogButtons('error', false)), ['later', 'retry'])
  assert.deepEqual(primary(dialogButtons('error', false)), ['retry'])
  assert.ok(dialogButtons('installed', true).every((b) => b.disabled))
})

test('nextFocusIndex: Tab and Shift+Tab cycle inside the list', () => {
  assert.equal(nextFocusIndex(0, 4, false), 1)
  assert.equal(nextFocusIndex(3, 4, false), 0, 'Tab from the last wraps to the first')
  assert.equal(nextFocusIndex(0, 4, true), 3, 'Shift+Tab from the first wraps to the last')
  assert.equal(nextFocusIndex(2, 4, true), 1)
  assert.equal(nextFocusIndex(-1, 4, false), 0, 'focus outside the dialog: Tab enters at the first')
  assert.equal(nextFocusIndex(-1, 4, true), 3, 'Shift+Tab enters at the last')
  assert.equal(nextFocusIndex(0, 1, false), 0)
  assert.equal(nextFocusIndex(0, 0, false), -1)
})
