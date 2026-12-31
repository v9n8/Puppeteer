// Unit tests for lib/serverDiagnosis.ts (why a server connection test failed).
// Run: node --test src/lib/__tests__/serverDiagnosis.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { DIAGNOSIS_CODES, diagnose, diagnosisCode, diagnosisView } from '../serverDiagnosis.ts'

const target = { host: '1.2.3.4', port: 2222, username: 'deploy', auth_method: 'agent' }
const server = (over = {}) => ({
  ...target,
  status: 'offline',
  last_error_code: 'auth',
  last_error_detail: 'deploy@1.2.3.4: Permission denied (publickey).',
  ...over,
})

test('every code maps to its own i18n keys', () => {
  assert.equal(DIAGNOSIS_CODES.length, 10)
  for (const code of DIAGNOSIS_CODES) {
    const d = diagnose(code, null, target)
    assert.equal(d.code, code)
    assert.equal(d.titleKey, `servers.diagnosis.codes.${code}.title`)
    assert.equal(d.explainKey, `servers.diagnosis.codes.${code}.explain`)
    assert.equal(d.fixKey, `servers.diagnosis.codes.${code}.fix`)
  }
})

test('an unknown, odd or missing code reads as unknown', () => {
  for (const code of ['weird', null, undefined, '', 'AUTH', ' auth ', '__proto__', 'constructor', 'toString']) {
    assert.equal(diagnosisCode(code), 'unknown', String(code))
  }
  assert.equal(diagnosisCode('auth'), 'auth')
  const d = diagnose('from-the-future', 'raw', target)
  assert.equal(d.code, 'unknown')
  assert.equal(d.titleKey, 'servers.diagnosis.codes.unknown.title')
  assert.equal(d.detail, 'raw')
})

test('the suggested command carries port, user and host', () => {
  assert.equal(diagnose('auth', null, target).command, 'ssh-copy-id -p 2222 deploy@1.2.3.4')
  assert.equal(diagnose('refused', null, target).command, 'sudo systemctl status ssh sshd')
  for (const code of DIAGNOSIS_CODES.filter((c) => c !== 'auth' && c !== 'refused')) {
    assert.equal(diagnose(code, null, target).command, null, code)
  }
  assert.equal(diagnose('auth', null, { ...target, host: '::1', port: 22, username: 'root' }).command, 'ssh-copy-id -p 22 root@::1')
  assert.equal(
    diagnose('auth', null, { ...target, host: 'db-1.example.com', port: 22, username: 'web_app.v2' }).command,
    'ssh-copy-id -p 22 web_app.v2@db-1.example.com',
  )
})

test('a key-file server gets no ssh-copy-id (it would copy the agent keys) and its own fix text', () => {
  const keyFile = { ...target, auth_method: 'key' }
  const d = diagnose('auth', null, keyFile)
  assert.equal(d.command, null)
  assert.equal(d.fixKey, 'servers.diagnosis.codes.auth.fixKeyFile')
  assert.equal(diagnose('auth', null, target).fixKey, 'servers.diagnosis.codes.auth.fix')
  assert.equal(diagnose('auth', null, { ...keyFile, host: 'h;id' }).command, null)
  assert.equal(diagnose('refused', null, keyFile).command, 'sudo systemctl status ssh sshd')
  assert.equal(diagnose('refused', null, keyFile).fixKey, 'servers.diagnosis.codes.refused.fix')
})

test('an agent server whose user or host is unsafe gets a fix text without a trailing colon', () => {
  const d = diagnose('auth', null, { ...target, username: '$(whoami)' })
  assert.equal(d.command, null)
  assert.equal(d.fixKey, 'servers.diagnosis.codes.auth.fixNoCommand')
})

test('no command when user or host could break out of a pasted shell line', () => {
  const bad = [
    { host: 'h;rm -rf ~', username: 'root' },
    { host: 'h', username: '$(whoami)' },
    { host: 'h', username: 'a b' },
    { host: "h'x", username: 'root' },
    { host: 'h', username: '-oProxyCommand=x' },
    { host: '-oX', username: 'root' },
    { host: 'h`id`', username: 'root' },
    { host: '', username: 'root' },
    { host: 'h', username: '' },
    { host: 'a@b', username: 'root' },
  ]
  for (const t of bad) {
    assert.equal(diagnose('auth', null, { ...target, ...t, port: 22 }).command, null, JSON.stringify(t))
  }
  for (const port of [0, 70000, 22.5, Number.NaN]) {
    assert.equal(diagnose('auth', null, { ...target, port }).command, null, String(port))
  }
})

test('a fresh result wins over the stored reason', () => {
  assert.deepEqual(diagnosisView({ ok: true, message: 'Connection succeeded', code: null, detail: null }, server()), { kind: 'ok' })

  const failed = diagnosisView({ ok: false, message: 'm', code: 'dns', detail: 'ssh: Could not resolve hostname' }, server())
  assert.equal(failed.kind, 'failed')
  assert.equal(failed.diagnosis.code, 'dns')
  assert.equal(failed.diagnosis.detail, 'ssh: Could not resolve hostname')

  // An invoke failure is not a probe result: its own text, not a stale stored reason.
  assert.deepEqual(diagnosisView({ ok: false, message: 'feature_disabled', code: null, detail: null }, server()), {
    kind: 'error',
    message: 'feature_disabled',
  })
})

test('without a fresh result, an offline server shows its stored reason', () => {
  const stored = diagnosisView(null, server())
  assert.equal(stored.kind, 'failed')
  assert.equal(stored.diagnosis.code, 'auth')
  assert.equal(stored.diagnosis.command, 'ssh-copy-id -p 2222 deploy@1.2.3.4')
  assert.equal(stored.diagnosis.detail, 'deploy@1.2.3.4: Permission denied (publickey).')

  const future = diagnosisView(null, server({ last_error_code: 'from-the-future', last_error_detail: 'raw' }))
  assert.equal(future.diagnosis.code, 'unknown')
  assert.equal(future.diagnosis.detail, 'raw')
  assert.equal(diagnosisView(null, server({ last_error_detail: '' })).diagnosis.detail, null)

  assert.equal(diagnosisView(null, server({ status: 'online' })), null, 'stale reason of a server now online')
  assert.equal(diagnosisView(null, server({ status: null })), null)
  assert.equal(diagnosisView(null, server({ last_error_code: null })), null, 'offline before the column existed')
})

test('every code has its title, explanation and fix in en and vi', () => {
  const placeholders = new Set(['user', 'host', 'port'])
  for (const locale of ['en', 'vi']) {
    const url = new URL(`../../i18n/locales/${locale}/servers.json`, import.meta.url)
    const diagnosis = JSON.parse(readFileSync(url, 'utf8')).diagnosis
    assert.ok(diagnosis, `${locale}: servers.diagnosis`)
    for (const key of ['ok', 'howToFix', 'technicalDetails', 'commandCopied']) {
      assert.ok(diagnosis[key], `${locale}: diagnosis.${key}`)
    }
    for (const code of DIAGNOSIS_CODES) {
      for (const part of ['title', 'explain', 'fix']) {
        const text = diagnosis.codes?.[code]?.[part]
        assert.ok(typeof text === 'string' && text.trim(), `${locale}: ${code}.${part}`)
        for (const [, name] of text.matchAll(/\{(\w+)\}/g)) {
          assert.ok(placeholders.has(name), `${locale}: ${code}.${part} uses {${name}}`)
        }
      }
    }
    for (const part of ['fixKeyFile', 'fixNoCommand']) {
      const text = diagnosis.codes.auth[part]
      assert.ok(text?.trim() && !text.trim().endsWith(':'), `${locale}: auth.${part}`)
    }
  }
})
