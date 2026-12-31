import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import type { ImpactPlan } from '@/lib/impactPlan'
import { EVT_TRASH_CHANGED } from '@/lib/trash'
import { ref } from 'vue'
import { sameTarget, withTestResult } from '@/lib/serverRows'
import type { SshAgentStatus } from '@/lib/sshAgentWarning'
import { logIgnored } from '@/lib/globalErrors'

export type AuthMethod = 'agent' | 'key'

/** Server summary — mirrors the Rust `VpsServer` (never the passphrase VALUE). */
export interface VpsServer {
  id: string
  label: string
  host: string
  port: number
  username: string
  auth_method: AuthMethod
  private_key_path: string | null
  tags: string | null
  status: 'online' | 'offline' | 'unknown' | null
  last_checked_at: string | null
  /** Why the last test failed (a diagnosis code) and the redacted end of ssh's stderr; null when ok. */
  last_error_code: string | null
  last_error_detail: string | null
  has_passphrase: boolean
  created_at: string
  /** "Production — always ask": every agent command on it waits for approval. */
  protected: boolean
}

export interface CreateServerPayload {
  label: string
  host: string
  port?: number | null
  username: string
  auth_method: AuthMethod
  private_key_path?: string | null
  private_key_source_path?: string | null
  tags?: string | null
  // null/'' → not stored (create) / kept unchanged (update).
  passphrase?: string | null
  // Omitted → off (create) / kept unchanged (update).
  protected?: boolean
}

export interface UpdateServerPayload extends CreateServerPayload {
  id: string
}

export interface TestConnectionResult {
  ok: boolean
  message: string
  /** Why it failed (lib/serverDiagnosis); null when ok or when the test did not run. */
  code: string | null
  detail: string | null
}

/** Mirrors the Rust `ServerHostKey`: `SHA256:<b64> (<TYPE>)` from the user's known_hosts, or null. */
export interface ServerHostKey {
  known_fingerprint: string | null
}

/** Mirrors the Rust `HostKeyPreview`: the key the server presents now, same format. */
export interface HostKeyPreview {
  fingerprint: string
}

/** A server mapped to a project under a deployment role — mirrors the Rust
 * `ProjectServer` (server summary + `role`, never the passphrase VALUE). */
export interface ProjectServer extends VpsServer {
  role: string
}

/** A live Project that has a server switched on — mirrors the Rust `ServerProject` (V3-52). */
export interface ServerProject {
  id: string
  name: string
  path: string
  color: string | null
  icon: string | null
  roles: string[]
}

/** One `vps_run` call on a server — mirrors the Rust `ServerCommand` (command and output
 * already redacted and cut by sidecar-mcp). */
export interface ServerCommand {
  id: string
  server_id: string
  project_id: string | null
  /** The live Project's name; null once it is in the Trash or gone. */
  project_name: string | null
  run_id: string | null
  source: string
  command: string
  /** null when ssh timed out, was stopped or could not start. */
  exit_code: number | null
  ok: boolean
  duration_ms: number
  output_tail: string | null
  created_at: string
}

export const useServersStore = defineStore('servers', () => {
  const items = ref<VpsServer[]>([])
  const loading = ref(false)
  const error = ref<string | null>(null)

  async function fetchServers() {
    loading.value = true
    error.value = null
    try {
      items.value = await invoke<VpsServer[]>('list_vps_servers')
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
    } finally {
      loading.value = false
    }
  }

  async function createServer(payload: CreateServerPayload): Promise<VpsServer> {
    const server = await invoke<VpsServer>('create_vps_server', { payload })
    await fetchServers()
    return server
  }

  async function updateServer(payload: UpdateServerPayload): Promise<VpsServer> {
    const server = await invoke<VpsServer>('update_vps_server', { payload })
    await fetchServers()
    return server
  }

  /** What moving the server to the Trash changes in the projects. */
  async function previewDeleteServer(id: string): Promise<ImpactPlan> {
    return invoke<ImpactPlan>('preview_delete_vps_server', { id })
  }

  async function deleteServer(id: string, expectedFingerprint?: string): Promise<void> {
    // The `trash:changed` listener below reloads the list.
    await invoke('delete_vps_server', { id, expectedFingerprint })
  }

  /**
   * `reload: false` (a batch of tests) only updates the tested row the way the
   * backend just stored it; the batch reloads the list once when it ends.
   */
  async function testConnection(id: string, { reload = true } = {}): Promise<TestConnectionResult> {
    const tested = items.value.find((s) => s.id === id)
    const result = await invoke<TestConnectionResult>('test_vps_connection', { id })
    await recordTest(id, tested, result, reload)
    return result
  }

  /** Shows a finished test on the server's row (`tested` = the row before it), as the backend stored it. */
  async function recordTest(id: string, tested: VpsServer | undefined, result: TestConnectionResult, reload: boolean) {
    const i = items.value.findIndex((s) => s.id === id)
    // An edit while the test ran: the backend kept the result off the row, so does the list.
    if (i >= 0 && tested && sameTarget(items.value[i], tested)) {
      items.value[i] = withTestResult(items.value[i], result, new Date().toISOString())
    }
    // Reflect the exact persisted status/last_checked_at in the list.
    if (reload) await fetchServers()
  }

  /** The host-key fingerprint this computer knows for the server. */
  async function hostKey(id: string): Promise<ServerHostKey> {
    return invoke<ServerHostKey>('server_host_key', { id })
  }

  /** The key the server presents now, to compare before trusting it. */
  async function previewNewHostKey(id: string): Promise<HostKeyPreview> {
    return invoke<HostKeyPreview>('preview_new_host_key', { id })
  }

  /** Replace the old known_hosts entry if the server still presents `expected`, then test again. */
  async function trustNewHostKey(id: string, expected: string): Promise<TestConnectionResult> {
    const tested = items.value.find((s) => s.id === id)
    const result = await invoke<TestConnectionResult>('trust_new_host_key', { id, expectedFingerprint: expected })
    await recordTest(id, tested, result, true)
    return result
  }

  /** Whether runs can load passphrase keys here (Windows agent service); `null` when unknown. */
  async function agentStatus(): Promise<SshAgentStatus | null> {
    try {
      return await invoke<SshAgentStatus>('ssh_agent_status')
    } catch {
      return null
    }
  }

  // --- Per-project mapping ---

  /** List the servers mapped to a project (server summary + role). */
  async function listForProject(projectId: string): Promise<ProjectServer[]> {
    return invoke<ProjectServer[]>('list_project_servers', { projectId })
  }

  /** The live Projects that have a server switched on (the reverse of `listForProject`). */
  async function listProjectsOf(serverId: string): Promise<ServerProject[]> {
    return invoke<ServerProject[]>('list_server_projects', { serverId })
  }

  /**
   * The server's `vps_run` log, newest first. `before` / `beforeId` = the last shown row's
   * `created_at` / `id` (`pageCursor`); both are needed so rows of one millisecond are not skipped.
   */
  async function listCommands(
    serverId: string,
    opts: { limit?: number; before?: string | null; beforeId?: string | null } = {},
  ): Promise<ServerCommand[]> {
    return invoke<ServerCommand[]>('list_server_commands', {
      serverId,
      limit: opts.limit ?? null,
      before: opts.before ?? null,
      beforeId: opts.beforeId ?? null,
    })
  }

  /** Map a server to a project under a role (empty role → 'production'). */
  async function mapToProject(
    projectId: string,
    serverId: string,
    role: string,
  ): Promise<void> {
    await invoke('map_server_to_project', { projectId, serverId, role })
  }

  /** Remove exactly the (project, server, role) mapping. */
  async function unmap(projectId: string, serverId: string, role: string): Promise<void> {
    await invoke('unmap_server', { projectId, serverId, role })
  }

  // A delete, Undo, restore or purge from the Trash changes the list.
  listen(EVT_TRASH_CHANGED, () => { void fetchServers() }).catch((err) => logIgnored('servers.listenTrash', err))

  return {
    items,
    loading,
    error,
    fetchServers,
    createServer,
    updateServer,
    previewDeleteServer,
    deleteServer,
    testConnection,
    hostKey,
    previewNewHostKey,
    trustNewHostKey,
    agentStatus,
    listForProject,
    listProjectsOf,
    listCommands,
    mapToProject,
    unmap,
  }
})
