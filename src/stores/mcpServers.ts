import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { startListsSync } from '@/lib/listsSync'
import { ref } from 'vue'
import { isConnectorServer, type ConnectorAccess } from '@/lib/mcpDiscovery'
import { TRASH_COMMANDS } from '@/lib/trashKinds'
import type { ImpactPlan } from '@/lib/impactPlan'
import type { BlankSecretKeysLike } from '@/lib/mcpRows'

export type McpTransport = 'stdio' | 'http' | 'sse'
/** `claudeai`: a managed claude.ai connector — no command / url, its description is the
 *  claude.ai name; its app-wide switch is `set_mcp_connector_enabled` (stores/mcpDiscovery). */
export type McpServerTransport = McpTransport | 'claudeai'

/** Server summary — mirrors the Rust `McpServer` (no secret VALUEs, only keys). */
export interface McpServer {
  id: string
  name: string
  description: string
  transport: McpServerTransport
  command: string | null
  args: string[]
  url: string | null
  env_keys: string[]
  header_keys: string[]
  enabled: boolean
  created_at: string
  /** Proposed by an agent (`mcp_server_propose`) and not reviewed yet: off until the user saves it. */
  proposed: boolean
  /** The Session that proposed it, and its title (null once that Session is gone). */
  proposed_run_id: string | null
  proposed_run_title: string | null
  proposed_at: string | null
  /** A claude.ai connector's access level (`full` / `read`); `full` on every other server. */
  connector_access?: ConnectorAccess | null
}

/** A server the MCP form edits, tests and exports: every one but a claude.ai connector. */
export type FormMcpServer<T extends McpServer = McpServer> = T & { transport: McpTransport }

export function isFormServer<T extends McpServer>(server: T): server is FormMcpServer<T> {
  return !isConnectorServer(server)
}

/** Server + per-project enabled flag — mirrors the Rust `ProjectMcpServer`. */
export interface ProjectMcpServer extends McpServer {
  enabled_for_project: boolean
}

/** A built-in server's app-wide + per-project switches — mirrors the Rust `ProjectBuiltinMcp`. */
export interface ProjectBuiltinMcp {
  name: string
  enabled_globally: boolean
  enabled_for_project: boolean
}

/** One server in a session's MCP menu — mirrors the Rust `RunMcpEntry` (UX-27). */
export interface RunMcpEntry {
  /** `server:<id>` or `builtin:<name>`: what `setRunOverride` takes. */
  key: string
  name: string
  builtin: boolean
  transport: McpServerTransport | null
  description: string
  /** On app-wide; off, the server is not injected whatever the session says. */
  available: boolean
  enabled_for_project: boolean
  /** What the session gets: on app-wide, on for the project and not switched off here. */
  enabled: boolean
  /** `override` when the session switched it off. */
  source: 'project' | 'override'
  /** The level keeping it off, which a session cannot undo (app wins); null: the session may switch it. */
  locked_by: 'app' | 'project' | null
}

/** One env/header secret row sent to the backend (`SecretEntry`). */
export interface SecretEntry {
  key: string
  // `undefined`/omitted on update = keep stored VALUE; a string overwrites it.
  value?: string
}

export interface CreateMcpServerPayload {
  name: string
  description: string
  transport: McpTransport
  command?: string | null
  args: string[]
  url?: string | null
  env: SecretEntry[]
  headers: SecretEntry[]
  enabled: boolean
}

export interface UpdateMcpServerPayload extends CreateMcpServerPayload {
  id: string
}

/** Unsaved form config; `id` (when editing) lets omitted secret VALUEs fall back to stored ones. */
export interface TestMcpConnectionPayload {
  id?: string
  transport: McpTransport
  command?: string | null
  args: string[]
  url?: string | null
  env: SecretEntry[]
  headers: SecretEntry[]
}

export interface TestConnectionResult {
  ok: boolean
  message: string
}

/** `import_mcp_server` result — mirrors the Rust `McpImport`: the new server, and the env / header
 *  keys whose value the file left empty (env first, each part sorted). */
export interface McpImport {
  server: McpServer
  empty_value_keys: string[]
}

/** One env var / header of a pasted draft — mirrors the Rust `PastedValue`. */
export interface PastedValue {
  key: string
  /** Empty when the text only had a placeholder. */
  value: string
  /** The value with the part to fill in as `…` (`Bearer …`). */
  hint: string | null
}

/** A server read from pasted setup text — mirrors the Rust `PastedServer`. */
export interface PastedServer {
  name: string
  transport: McpTransport
  command: string | null
  args: string[]
  url: string | null
  env: PastedValue[]
  headers: PastedValue[]
}

/** Engine / model / account "Add with AI" asks; empty model or account = the engine's default. */
export interface McpSetupTarget {
  engine: 'claude' | 'codex'
  model: string
  accountId: string
}

/** "Add with AI" result — mirrors the Rust `McpSetupDrafts`. */
export interface McpSetupDrafts {
  servers: PastedServer[]
  /** Read by the AI (no known format matched): worth a closer look. */
  by_ai: boolean
}

export const useMcpServersStore = defineStore('mcpServers', () => {
  const items = ref<McpServer[]>([])
  const loading = ref(false)
  const error = ref<string | null>(null)
  /** Bumped when another window (or the remote) changed the servers: lists the
   *  store does not hold (a project's, a session's) watch it to re-read. */
  const revision = ref(0)
  let fetched = false

  // One listener per window for the store's lifetime (lib/listsSync.ts).
  void startListsSync(listen, 'mcp_servers', async () => {
    revision.value++
    if (fetched) await fetchServers()
  })

  async function fetchServers() {
    fetched = true
    loading.value = true
    error.value = null
    try {
      items.value = await invoke<McpServer[]>('list_mcp_servers')
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
    } finally {
      loading.value = false
    }
  }

  async function getServer(id: string): Promise<McpServer> {
    return invoke<McpServer>('get_mcp_server', { id })
  }

  /** Keys of a saved server that hold no value; null until the secret store is in memory. */
  async function blankSecretKeys(id: string): Promise<BlankSecretKeysLike | null> {
    return invoke<BlankSecretKeysLike | null>('mcp_blank_secret_keys', { id })
  }

  async function createServer(payload: CreateMcpServerPayload): Promise<McpServer> {
    const server = await invoke<McpServer>('create_mcp_server', { payload })
    await fetchServers()
    return server
  }

  async function updateServer(payload: UpdateMcpServerPayload): Promise<McpServer> {
    const server = await invoke<McpServer>('update_mcp_server', { payload })
    await fetchServers()
    return server
  }

  /** What moving it to the Trash unlinks: projects, sessions' own switches. */
  function previewDelete(id: string): Promise<ImpactPlan> {
    return invoke<ImpactPlan>('preview_delete_mcp_server', { id })
  }

  /** Moves it to the Trash; `restoreServer` (the toast's Undo) brings it back, not its links. */
  async function deleteServer(id: string, expectedFingerprint?: string): Promise<void> {
    await invoke('delete_mcp_server', { id, expectedFingerprint })
    await fetchServers()
  }

  /** Who keeps a link to it while it is off app-wide. */
  function previewDisable(id: string): Promise<ImpactPlan> {
    return invoke<ImpactPlan>('preview_disable_mcp_server', { id })
  }

  /** Off app-wide; turning it on again goes through `updateServer`. */
  async function disableServer(id: string, expectedFingerprint?: string): Promise<void> {
    await invoke('disable_mcp_server', { id, expectedFingerprint })
    await fetchServers()
  }

  async function restoreServer(id: string): Promise<void> {
    await invoke(TRASH_COMMANDS.restore, { kind: 'mcp_server', id })
    await fetchServers()
  }

  async function listForProject(projectId: string): Promise<ProjectMcpServer[]> {
    return invoke<ProjectMcpServer[]>('list_project_mcp_servers', { projectId })
  }

  async function setForProject(projectId: string, serverIds: string[]): Promise<void> {
    await invoke('set_project_mcp_servers', { projectId, serverIds })
  }

  async function listBuiltinForProject(projectId: string): Promise<ProjectBuiltinMcp[]> {
    return invoke<ProjectBuiltinMcp[]>('list_project_builtin_mcp', { projectId })
  }

  async function setBuiltinForProject(projectId: string, name: string, enabled: boolean): Promise<void> {
    await invoke('set_project_builtin_mcp_enabled', { projectId, name, enabled })
  }

  async function listForRun(runId: string): Promise<RunMcpEntry[]> {
    return invoke<RunMcpEntry[]>('get_run_mcp', { runId })
  }

  /** Switch a server on/off for one session; `null` follows the project again. */
  async function setRunOverride(runId: string, key: string, enabled: boolean | null): Promise<RunMcpEntry[]> {
    return invoke<RunMcpEntry[]>('set_run_mcp_override', { runId, key, enabled })
  }

  /** Switch a built-in server on/off app-wide (`mcp_builtin_<name>_enabled`). */
  async function setBuiltinEnabled(name: string, enabled: boolean): Promise<void> {
    await invoke('set_builtin_mcp_enabled', { name, enabled })
  }

  /** Test the editor's current (possibly unsaved) config. */
  async function testConnection(payload: TestMcpConnectionPayload): Promise<TestConnectionResult> {
    return invoke<TestConnectionResult>('test_mcp_connection', { payload })
  }

  /** Drafts from pasted setup text (a config block or an install command); [] when none matches. */
  async function parseSetupText(text: string): Promise<PastedServer[]> {
    return invoke<PastedServer[]>('parse_mcp_setup_text', { text })
  }

  /** Drafts from pasted text or a README link: a known format first, the AI on `target` otherwise. */
  async function draftServers(text: string, target: McpSetupTarget): Promise<McpSetupDrafts> {
    return invoke<McpSetupDrafts>('draft_mcp_servers', {
      text,
      engine: target.engine,
      model: target.model,
      accountId: target.accountId || null,
    })
  }

  /** Without `includeSecrets` the file keeps the key names with empty values. */
  async function exportServer(id: string, path: string, includeSecrets = false): Promise<void> {
    await invoke('export_mcp_server', { id, path, includeSecrets })
  }

  async function importServer(path: string): Promise<McpImport> {
    const imported = await invoke<McpImport>('import_mcp_server', { path })
    await fetchServers()
    return imported
  }

  return {
    items,
    loading,
    error,
    revision,
    fetchServers,
    getServer,
    blankSecretKeys,
    createServer,
    updateServer,
    previewDelete,
    deleteServer,
    previewDisable,
    disableServer,
    restoreServer,
    listForProject,
    setForProject,
    listBuiltinForProject,
    setBuiltinForProject,
    setBuiltinEnabled,
    listForRun,
    setRunOverride,
    testConnection,
    parseSetupText,
    draftServers,
    exportServer,
    importServer,
  }
})
