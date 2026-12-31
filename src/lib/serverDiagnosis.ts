// Why a server connection test failed, as the Overview tab explains it: the
// i18n keys of a failure code and the command that fixes it, when there is one.

export const DIAGNOSIS_CODES = [
  'dns',
  'refused',
  'timeout',
  'auth',
  'host_key_changed',
  'key_unreadable',
  'passphrase',
  'agent_unavailable',
  'ssh_missing',
  'unknown',
] as const

export type DiagnosisCode = (typeof DIAGNOSIS_CODES)[number]

export interface Diagnosis {
  code: DiagnosisCode
  titleKey: string
  explainKey: string
  fixKey: string
  command: string | null
  detail: string | null
}

/** The server fields a suggested command is built from. */
export interface DiagnosisTarget {
  host: string
  port: number
  username: string
  auth_method: 'agent' | 'key'
}

export interface DiagnosisServer extends DiagnosisTarget {
  status: string | null
  last_error_code: string | null
  last_error_detail: string | null
}

export interface DiagnosisResult {
  ok: boolean
  message: string
  code: string | null
  detail: string | null
}

export type DiagnosisView =
  | { kind: 'ok' }
  | { kind: 'failed'; diagnosis: Diagnosis }
  | { kind: 'error'; message: string }
  | null

const KNOWN: ReadonlySet<string> = new Set(DIAGNOSIS_CODES)

// The command is pasted into a shell: only plain names make it into one, so a
// stored value can never add a second command or an ssh option.
const SAFE_USER = /^[A-Za-z0-9._][A-Za-z0-9._-]*$/
const SAFE_HOST = /^(?:[A-Za-z0-9._][A-Za-z0-9._-]*|\[?[0-9A-Fa-f:.]*:[0-9A-Fa-f:.]*\]?)$/

/** A code from the backend or the DB; anything else (a newer app's code) is `unknown`. */
export function diagnosisCode(code: string | null | undefined): DiagnosisCode {
  return code != null && KNOWN.has(code) ? (code as DiagnosisCode) : 'unknown'
}

// Debian/Ubuntu name the unit `ssh` (the `sshd` alias exists only when it is
// enabled, not under Ubuntu's socket activation); RHEL, Fedora and Arch name it
// `sshd`: ask for both.
function suggestedCommand(code: DiagnosisCode, { host, port, username, auth_method }: DiagnosisTarget): string | null {
  if (code === 'refused') return 'sudo systemctl status ssh sshd'
  // Without -i, ssh-copy-id copies the agent's keys: right for an agent server,
  // the wrong key for one that signs in with a key file.
  if (code !== 'auth' || auth_method !== 'agent') return null
  const validPort = Number.isInteger(port) && port >= 1 && port <= 65535
  if (!validPort || !SAFE_USER.test(username) || !SAFE_HOST.test(host)) return null
  return `ssh-copy-id -p ${port} ${username}@${host}`
}

export function diagnose(code: string | null, detail: string | null, server: DiagnosisTarget): Diagnosis {
  const known = diagnosisCode(code)
  const base = `servers.diagnosis.codes.${known}`
  const command = suggestedCommand(known, server)
  return {
    code: known,
    titleKey: `${base}.title`,
    explainKey: `${base}.explain`,
    fixKey: fixKey(known, server, command),
    command,
    detail: detail || null,
  }
}

// The auth fix text ends in ":" to lead into its command; without one it needs
// a text that reads complete on its own.
function fixKey(code: DiagnosisCode, server: DiagnosisTarget, command: string | null): string {
  const base = `servers.diagnosis.codes.${code}`
  if (code !== 'auth' || command) return `${base}.fix`
  return server.auth_method === 'key' ? `${base}.fixKeyFile` : `${base}.fixNoCommand`
}

/**
 * What the Overview shows: the test just run, else the reason stored by the
 * last failed test (so it survives a restart). A result without a code is an
 * invoke error, not a probe outcome: its own text, never a stale stored reason.
 */
export function diagnosisView(result: DiagnosisResult | null, server: DiagnosisServer): DiagnosisView {
  if (result) {
    if (result.ok) return { kind: 'ok' }
    if (result.code == null) return { kind: 'error', message: result.message }
    return { kind: 'failed', diagnosis: diagnose(result.code, result.detail, server) }
  }
  if (server.status !== 'offline' || !server.last_error_code) return null
  return { kind: 'failed', diagnosis: diagnose(server.last_error_code, server.last_error_detail, server) }
}
