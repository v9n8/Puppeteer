import { defineStore } from 'pinia'
import { reactive, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import {
  groupToolPermissions,
  importLegacyToolPermissions,
  type ProjectToolPerms,
  type ToolDecision,
  type ToolPermission,
  type ToolPermissionImport,
} from '@/lib/toolPermissions'
import { logIgnored } from '@/lib/globalErrors'

/** Emitted by the backend when a project's standing permissions changed (any window). */
const EVT_CHANGED = 'tool-permissions:changed'

/**
 * Standing tool permissions the user chose ("allow always" / "deny always"),
 * persisted per project in the DB (`commands::tool_permissions`, UX-31). The
 * live session keeps its own in-memory copies for the current run, but those
 * are wiped when a run ends or the app reloads — so a standing choice would
 * only ever hold for one run. Keeping it here makes it stick across runs and
 * app restarts, scoped to the project it was granted in. Every window (pop-outs
 * included) reads the same rows and reloads on change.
 *
 * Matching is exact by tool name: for MCP tools the name is the full
 * `mcp__<server>__<tool>`, so each tool is remembered individually.
 *
 * Reads are synchronous from this cache; writes update it at once and save in
 * the background, so the prompt flow behaves as it did with localStorage.
 */
export const useToolPermissionsStore = defineStore('toolPermissions', () => {
  const byProject = reactive<Record<string, ProjectToolPerms>>({})
  /** The first load from the DB is done (until then the cache is empty). */
  const loaded = ref(false)
  let ready: Promise<void> | null = null

  // Writes in flight per project: a reload must not put back what they are
  // changing, so it waits (`stale`) until the last one is done.
  const pending = new Map<string, number>()
  const stale = new Set<string>()
  const changeListeners = new Set<(projectId: string | null) => void>()

  function notify(projectId: string | null) {
    for (const cb of changeListeners) {
      try { cb(projectId) } catch { /* a listener error must not break the others */ }
    }
  }

  /** Called after the cache took a reload: `projectId`, or `null` for any project. */
  function onChange(cb: (projectId: string | null) => void): () => void {
    changeListeners.add(cb)
    return () => changeListeners.delete(cb)
  }

  function setProject(projectId: string, perms: ProjectToolPerms | undefined) {
    if (perms && (perms.allow.length || perms.deny.length)) byProject[projectId] = perms
    else delete byProject[projectId]
  }

  async function reloadAll() {
    const rows = await invoke<ToolPermission[]>('list_project_tool_permissions', { projectId: null })
    const grouped = groupToolPermissions(rows)
    for (const id of new Set([...Object.keys(byProject), ...Object.keys(grouped)])) {
      if (pending.has(id)) stale.add(id)
      else setProject(id, grouped[id])
    }
    notify(null)
  }

  async function reload(projectId: string | null) {
    if (projectId === null) return reloadAll()
    if (pending.has(projectId)) {
      stale.add(projectId)
      return
    }
    const rows = await invoke<ToolPermission[]>('list_project_tool_permissions', { projectId })
    if (pending.has(projectId)) {
      stale.add(projectId)
      return
    }
    setProject(projectId, groupToolPermissions(rows)[projectId])
    notify(projectId)
  }

  function localStorageOrNull(): Storage | null {
    try {
      return typeof localStorage === 'undefined' ? null : localStorage
    } catch {
      return null
    }
  }

  /**
   * Load the rows once (later calls share the same promise). It first copies the
   * decisions older versions kept in localStorage.
   */
  function init(): Promise<void> {
    ready ??= (async () => {
      const result = await importLegacyToolPermissions(localStorageOrNull(), (entries: ToolPermissionImport[]) =>
        invoke('import_project_tool_permissions', { entries }),
      )
      if (result === 'failed') console.warn('[toolPermissions] copying the saved choices into the database failed; retried next start')
      try {
        await listen<{ project_id?: string | null }>(EVT_CHANGED, (event) => {
          void reload(event.payload?.project_id ?? null).catch((err) => logIgnored('toolPermissions.reloadOnEvent', err))
        })
      } catch {
        /* no event bus (backend gone): this window's own writes still show */
      }
      try {
        await reloadAll()
      } catch (e) {
        console.warn('[toolPermissions] load failed', e)
      }
      loaded.value = true
    })()
    return ready
  }

  async function save(projectId: string, tool: string, decision: ToolDecision | null) {
    pending.set(projectId, (pending.get(projectId) ?? 0) + 1)
    try {
      await invoke('set_project_tool_permission', { projectId, toolName: tool, decision })
    } catch (e) {
      console.warn('[toolPermissions] save failed', e)
      // Show what the DB really holds once the other writes are done.
      stale.add(projectId)
    } finally {
      const left = (pending.get(projectId) ?? 1) - 1
      if (left > 0) pending.set(projectId, left)
      else {
        pending.delete(projectId)
        if (stale.delete(projectId)) void reload(projectId).catch((err) => logIgnored('toolPermissions.reloadStale', err))
      }
    }
  }

  function entry(projectId: string): ProjectToolPerms {
    return byProject[projectId] ?? (byProject[projectId] = { allow: [], deny: [] })
  }

  function prune(projectId: string) {
    const e = byProject[projectId]
    if (e && !e.allow.length && !e.deny.length) delete byProject[projectId]
  }

  function getAllow(projectId: string): string[] {
    const e = projectId && byProject[projectId]
    return e ? [...e.allow] : []
  }

  function getDeny(projectId: string): string[] {
    const e = projectId && byProject[projectId]
    return e ? [...e.deny] : []
  }

  /** Always-allow a tool (clears any standing deny for it). */
  function allow(projectId: string, tool: string) {
    if (!projectId || !tool) return
    const e = entry(projectId)
    const d = e.deny.indexOf(tool)
    if (d !== -1) e.deny.splice(d, 1)
    if (!e.allow.includes(tool)) e.allow.push(tool)
    void save(projectId, tool, 'allow')
  }

  /** Always-deny a tool (clears any standing allow for it). */
  function deny(projectId: string, tool: string) {
    if (!projectId || !tool) return
    const e = entry(projectId)
    const a = e.allow.indexOf(tool)
    if (a !== -1) e.allow.splice(a, 1)
    if (!e.deny.includes(tool)) e.deny.push(tool)
    void save(projectId, tool, 'deny')
  }

  /** Forget any standing decision for a tool (used to revoke). */
  function reset(projectId: string, tool: string) {
    const e = byProject[projectId]
    if (!e) return
    const a = e.allow.indexOf(tool)
    if (a !== -1) e.allow.splice(a, 1)
    const d = e.deny.indexOf(tool)
    if (d !== -1) e.deny.splice(d, 1)
    prune(projectId)
    void save(projectId, tool, null)
  }

  void init()

  return { byProject, loaded, init, onChange, getAllow, getDeny, allow, deny, reset }
})
